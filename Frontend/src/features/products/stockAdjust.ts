//! Stock adjustment rules for the screen (StockAdjust design, phase 1).
//!
//! The API takes a free-text reason and signed lines; it has no reason codes. The
//! screen's "what happened" choice decides the line's direction and is written at
//! the start of the reason ("Damaged: cartons crushed"), so the list can show it
//! again. Quantities are whole numbers of the chosen unit, never fractions.

import type { ApiError, Me, Schemas } from "../../api/client";

export type Balance = Schemas["BalanceDto"];
export type Bucket = Schemas["StockBucketDto"];
export type AdjustmentBody = Schemas["AdjustmentRequest"];

export type AdjustType = "damaged" | "expired" | "lost" | "count" | "found" | "return";

export interface AdjustTypeInfo {
  id: AdjustType;
  label: string;
  hint: string;
  /** -1 takes stock, +1 adds it, 0 lets the user choose (a count can go either way). */
  sign: -1 | 0 | 1;
}

export const ADJUST_TYPES: AdjustTypeInfo[] = [
  { id: "damaged", label: "Damaged", hint: "Broken, crushed, wet", sign: -1 },
  { id: "expired", label: "Expired", hint: "Past expiry date", sign: -1 },
  { id: "lost", label: "Lost / theft", hint: "Cannot be found", sign: -1 },
  { id: "count", label: "Count correction", hint: "Physical count differs", sign: 0 },
  { id: "found", label: "Found stock", hint: "Not on the system", sign: 1 },
  { id: "return", label: "Return to supplier", hint: "Sent back with a note", sign: -1 },
];

export function adjustType(id: AdjustType): AdjustTypeInfo {
  return ADJUST_TYPES.find((t) => t.id === id) ?? ADJUST_TYPES[0]!;
}

export const REASON_MAX = 500;

/** "Damaged: cartons crushed in bay 4", or just the type when there is no note. */
export function composeReason(type: AdjustType, note: string): string {
  const label = adjustType(type).label;
  const text = note.trim();
  return text ? `${label}: ${text}` : label;
}

/** How long the note may be once the type label is in front of it. */
export function noteLimit(type: AdjustType): number {
  return REASON_MAX - adjustType(type).label.length - 2;
}

/** The type and note back out of a reason this screen wrote; anything else is a note. */
export function parseReason(reason: string | null | undefined): {
  type: AdjustTypeInfo | null;
  note: string;
} {
  const text = (reason ?? "").trim();
  for (const t of ADJUST_TYPES) {
    if (text === t.label) return { type: t, note: "" };
    if (text.startsWith(`${t.label}:`)) {
      return { type: t, note: text.slice(t.label.length + 1).trim() };
    }
  }
  return { type: null, note: text };
}

/** A unit the quantity can be entered in: the SKU's base unit, or an approved unit. */
export interface EntryUnit {
  code: string;
  numerator: number;
  denominator: number;
}

/** Whole base units for `qty` of `unit`, or null when it does not come out whole. */
export function toBase(qty: number, unit: EntryUnit): number | null {
  const scaled = qty * unit.numerator;
  if (!Number.isSafeInteger(scaled) || scaled % unit.denominator !== 0) return null;
  return scaled / unit.denominator;
}

/** A whole number from the quantity box, or null while it is not one (exact, no floats). */
export function parseQty(text: string): number | null {
  const t = text.trim();
  if (!/^\d{1,9}$/.test(t)) return null;
  const n = Number(t);
  return n > 0 ? n : null;
}

/** Permissions the user holds at a branch: the organization's plus that branch's. */
export function branchPermissions(me: Me, branchId: string | null | undefined): Set<string> {
  const perms = new Set(me.organization_permissions);
  const access = me.branches.find((b) => b.branch.id === branchId);
  for (const p of access?.permissions ?? []) perms.add(p);
  return perms;
}

export function canAt(me: Me, branchId: string | null | undefined, permission: string): boolean {
  return !!branchId && branchPermissions(me, branchId).has(permission);
}

/** Active branches where the user holds `permission`, working branch first. */
export function branchesWith(me: Me, permission: string): Schemas["BranchDto"][] {
  const list = me.branches
    .filter((b) => b.branch.active)
    .filter((b) => canAt(me, b.branch.id, permission))
    .map((b) => b.branch);
  return list.sort(
    (a, b) => Number(b.id === me.working_branch_id) - Number(a.id === me.working_branch_id),
  );
}

/** The branch to start on: the one asked for if allowed, else the first allowed. */
export function pickBranch(
  allowed: Array<{ id: string }>,
  wanted: string | undefined,
): string | null {
  if (wanted && allowed.some((b) => b.id === wanted)) return wanted;
  return allowed[0]?.id ?? null;
}

export const BUCKET_LABEL: Record<Bucket, string> = {
  available: "Available",
  quarantine: "Quarantine",
  damaged: "Damaged",
  expired: "Expired",
  on_hold: "On hold",
  returned: "Returned",
  rejected: "Rejected",
  recalled: "Recalled",
  suspected_fake: "Suspected fake",
};

export function balanceKey(b: Pick<Balance, "location_id" | "batch_id" | "bucket">): string {
  return `${b.location_id}|${b.batch_id}|${b.bucket}`;
}

/** What the user is about to post, before it goes to the API. */
export interface Draft {
  type: AdjustType;
  /** For a count correction: add (+1) or remove (-1). */
  direction: 1 | -1;
  skuId: string;
  /** An existing balance, or "new" for a lot not on the system yet (adding only). */
  balance: Balance | "new" | null;
  newLot: { locationId: string; lotNumber: string; expiry: string };
  qty: number | null;
  unit: EntryUnit;
  note: string;
}

export function draftSign(d: Pick<Draft, "type" | "direction">): 1 | -1 {
  const s = adjustType(d.type).sign;
  return s === 0 ? d.direction : s;
}

/** Why the draft can't be posted yet, or null when it can. */
export function blocker(d: Draft): string | null {
  const sign = draftSign(d);
  if (!d.skuId) return "Choose the pack.";
  if (!d.balance) return sign > 0 ? "Choose the batch, or a new lot." : "Choose the batch.";
  if (d.balance === "new") {
    if (sign < 0) return "Stock can only be taken from a recorded batch.";
    if (!d.newLot.locationId) return "Choose where the stock is.";
    if (!d.newLot.lotNumber.trim()) return "Enter the lot number from the pack.";
    if (!/^\d{4}-\d{2}(-\d{2})?$/.test(d.newLot.expiry.trim()))
      return "Enter the expiry as on the pack (YYYY-MM or YYYY-MM-DD).";
  }
  if (d.qty == null) return "Enter a whole quantity above zero.";
  const base = toBase(d.qty, d.unit);
  if (base == null) return `That isn't a whole number of base units.`;
  if (d.balance !== "new" && sign < 0 && base > d.balance.quantity)
    return "That is more than the batch holds.";
  if (d.note.trim().length > noteLimit(d.type)) return "The note is too long.";
  return null;
}

/** The request body. Quantities are whole, signed numbers of the entered unit. */
export function toBody(d: Draft): AdjustmentBody {
  const sign = draftSign(d);
  const qty = (d.qty ?? 0) * sign;
  const line =
    d.balance === "new"
      ? {
          location_id: d.newLot.locationId,
          sku_id: d.skuId,
          lot_number: d.newLot.lotNumber.trim(),
          expiry: d.newLot.expiry.trim(),
          bucket: "available" as const,
          quantity: qty,
          unit: d.unit.code,
        }
      : {
          location_id: d.balance!.location_id,
          sku_id: d.skuId,
          batch_id: d.balance!.batch_id,
          bucket: d.balance!.bucket,
          quantity: qty,
          unit: d.unit.code,
        };
  return { reason: composeReason(d.type, d.note), lines: [line] };
}

/** On hand in the chosen balance before and after, in base units. */
export function preview(d: Draft): { before: number; after: number | null } {
  const before = d.balance && d.balance !== "new" ? d.balance.quantity : 0;
  const base = d.qty == null ? null : toBase(d.qty, d.unit);
  return { before, after: base == null ? null : before + draftSign(d) * base };
}

const ADJUST_ERRORS: Record<string, string> = {
  INSUFFICIENT_STOCK:
    "Not enough stock in this batch for that quantity. It may have moved since you opened the screen; reload the batches.",
  BATCH_EXPIRED:
    "This batch has expired at the branch, so stock can't be added to its available stock.",
  BATCH_MISMATCH: "This lot is already recorded with another expiry date. Check the pack.",
  UNVERIFIED_SKU: "This pack isn't approved yet, so it can't hold stock.",
  INVALID_UOM: "That unit can't be used for this pack.",
  QUANTITY_PRECISION: "That quantity doesn't come to a whole number of base units.",
  IDEMPOTENCY_CONFLICT:
    "This adjustment was already sent with other details. Check recent adjustments before posting again.",
  ALREADY_REVERSED: "This adjustment has already been reversed.",
  INVALID_STATE: "A reversal can't be reversed. Post a new adjustment instead.",
  FORBIDDEN: "You can't post adjustments at this branch.",
  NOT_FOUND: "The branch, location, pack or batch wasn't found. Reload and try again.",
};

/** A plain-language headline for an adjustment or reversal error. */
export function adjustErrorTitle(e: ApiError): string {
  if (e.code === "VALIDATION_FAILED") return "Check the highlighted fields.";
  return ADJUST_ERRORS[e.code] ?? e.message;
}

/** Field errors from the API, keyed by the form field they belong to. */
export function formFieldErrors(e: ApiError | null): Partial<Record<FormField, string>> {
  const out: Partial<Record<FormField, string>> = {};
  for (const f of e?.fields ?? []) {
    const field = FIELD_OF[f.field.replace(/^lines\[\d+\]\./, "")] ?? null;
    if (field) out[field] ??= f.message;
  }
  return out;
}

type FormField = "note" | "quantity" | "unit" | "lot" | "expiry" | "location" | "batch";
const FIELD_OF: Record<string, FormField> = {
  reason: "note",
  quantity: "quantity",
  unit: "unit",
  lot_number: "lot",
  expiry: "expiry",
  location_id: "location",
  batch_id: "batch",
};

/** Net change of a posting's lines for one SKU, in base units. */
export function netQuantity(lines: Array<{ quantity: number }>): number {
  return lines.reduce((n, l) => n + l.quantity, 0);
}

/** An expiry as the pack shows it: "Mar 2028" for a month, "15 Jun 2028" for a day. */
export function expiryLabel(iso: string, precision: string): string {
  const d = new Date(`${iso.slice(0, 10)}T00:00:00`);
  if (Number.isNaN(d.getTime())) return iso;
  return precision === "month"
    ? d.toLocaleDateString("en-GB", { month: "short", year: "numeric" })
    : d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

/** Ledger reference as people read it: the branch's posting number. */
export function postingRef(seq: number): string {
  return `#${String(seq).padStart(5, "0")}`;
}

export function signed(n: number): string {
  const abs = new Intl.NumberFormat("en-KE").format(Math.abs(n));
  return n < 0 ? `−${abs}` : `+${abs}`;
}
