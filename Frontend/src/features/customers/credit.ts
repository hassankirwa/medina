//! Customer credit words and rules the screens share (plan `sales-customers` phase 2, designs
//! S2e, S4, CR1, CR2): who may see and change credit (BD-51), limit request statuses, the
//! credit summary's figures ("used / limit", "over by"), the age bands, and the checks the
//! limit request and balance forms run before sending. Money stays decimal strings, worked
//! exactly (priceMath); the API repeats every check.

import type { Me, Schemas } from "../../api/client";
import { compareDecimal, formatKes, fromMicro, toMicro } from "../products/priceMath";

export type CreditSummary = Schemas["CreditSummaryDto"];
export type Ageing = Schemas["AgeingDto"];
export type LimitRequestStatus = Schemas["LimitRequestStatusDto"];

// ------------------------------------------------------------------- who may do what

export interface CreditAccess {
  /** Requests limits, records and uploads balances: `customers.credit.manage`. */
  manage: boolean;
  /** Approves or rejects limit requests: `customers.credit.approve`. */
  approve: boolean;
  /** Sees age bands, balance history, limit requests and uploads (BD-51). */
  detail: boolean;
}

export function creditAccess(me: Me): CreditAccess {
  const has = (p: string) =>
    me.organization_permissions.includes(p) || me.branches.some((b) => b.permissions.includes(p));
  const manage = has("customers.credit.manage");
  const approve = has("customers.credit.approve");
  return { manage, approve, detail: manage || approve };
}

// ------------------------------------------------------------------- words

export const REQUEST_STATUSES: LimitRequestStatus[] = [
  "submitted",
  "approved",
  "rejected",
  "withdrawn",
];
export const REQUEST_STATUS_LABEL: Record<LimitRequestStatus, string> = {
  submitted: "Awaiting approval",
  approved: "Approved",
  rejected: "Rejected",
  withdrawn: "Withdrawn",
};
export const REQUEST_STATUS_TONE: Record<LimitRequestStatus, string> = {
  submitted: "bg-warning-50 text-warning",
  approved: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
  withdrawn: "bg-line/60 text-ink-muted",
};

export function isRequestStatus(v: unknown): v is LimitRequestStatus {
  return REQUEST_STATUSES.includes(v as LimitRequestStatus);
}

export const CREDIT_ERROR: Record<string, string> = {
  LIMIT_REQUEST_OPEN:
    "This customer already has a limit request waiting. Decide or withdraw it first.",
  SELF_APPROVAL: "You created this request. Another approver must decide.",
  VERSION_CONFLICT: "Someone changed this request. Reload to see their changes.",
  FILE_ALREADY_IMPORTED: "This file was already applied. Nothing was recorded twice.",
  NOT_FOUND: "This doesn't exist, or you can't see it.",
};

/** The age bands, in order, with their column words. */
export const BANDS: Array<{ key: keyof Ageing; label: string }> = [
  { key: "not_due", label: "Not due" },
  { key: "days_1_30", label: "1–30" },
  { key: "days_31_60", label: "31–60" },
  { key: "days_61_90", label: "61–90" },
  { key: "days_90_plus", label: "90+" },
];

// ------------------------------------------------------------------- figures

/** "KES 1,234.50", or "—". */
export const kes = formatKes;

/** "94,800.00 / 100,000.00" for the list; "Cash only" without a limit. */
export function usedOfLimit(c: CreditSummary): string {
  if (c.credit_limit == null) return "Cash only";
  return `${plain(c.used)} / ${plain(c.credit_limit)}`;
}

/** A decimal string with thousands separators, no currency: "94,800.00". */
export function plain(v: string | null | undefined): string {
  return formatKes(v).replace(/^(− )?KES /, (_m, neg: string | undefined) => (neg ? "−" : ""));
}

/** How far over the limit a customer is ("11,200.00"), or null when within it. */
export function overBy(c: CreditSummary): string | null {
  if (!c.over_limit || c.credit_limit == null) return null;
  const used = toMicro(c.used);
  const limit = toMicro(c.credit_limit);
  if (used == null || limit == null || used <= limit) return null;
  return fromMicro(used - limit, 2);
}

/** The used bar's width, 0–100, from `used_percent`. */
export function barWidth(c: CreditSummary): number {
  const n = Number(c.used_percent ?? "0");
  if (!Number.isFinite(n)) return 0;
  return Math.max(0, Math.min(100, n));
}

/** Bar colour: red over the limit, amber from 90%, green below. */
export function barTone(c: CreditSummary): string {
  if (c.over_limit) return "bg-danger";
  if (Number(c.used_percent ?? "0") >= 90) return "bg-warning";
  return "bg-success";
}

/** Requested − current, signed, with the percent change when there was a limit. */
export function limitChange(current: string | null | undefined, requested: string): string {
  const c = toMicro(current ?? "0") ?? 0n;
  const r = toMicro(requested);
  if (r == null) return "";
  const d = r - c;
  const sign = d > 0n ? "+" : d < 0n ? "−" : "";
  const abs = d < 0n ? -d : d;
  const amount = `${sign}${plain(fromMicro(abs, 2))}`;
  if (c === 0n) return amount;
  // Tenths of a percent, rounded half up in exact integers (never through a float).
  const tenths = (abs * 2000n + c) / (2n * c);
  const whole = tenths / 10n;
  const pct = tenths % 10n === 0n ? `${whole}` : `${whole}.${tenths % 10n}`;
  return `${amount} (${sign}${pct}%)`;
}

// ------------------------------------------------------------------- forms

const MONEY = /^-?\d{1,12}(\.\d{1,2})?$/;

/** Cleans a typed amount ("130,000" → "130000"); "" stays "". */
export function cleanAmount(raw: string): string {
  return raw.replace(/[,\s]/g, "").trim();
}

export interface LimitRequestErrors {
  requested_limit?: string;
  reason?: string;
}

export function checkLimitRequest(
  form: { requested_limit: string; reason: string },
  current: string | null | undefined,
): LimitRequestErrors {
  const out: LimitRequestErrors = {};
  const v = cleanAmount(form.requested_limit);
  if (!v) out.requested_limit = "Enter the new limit.";
  else if (!MONEY.test(v) || v.startsWith("-"))
    out.requested_limit = "A shilling amount, zero or more, with at most 2 decimals.";
  else if (current != null && compareDecimal(v, current) === 0)
    out.requested_limit = "That is the current limit.";
  if (!form.reason.trim()) out.reason = "Give a reason.";
  else if (form.reason.trim().length > 1000) out.reason = "At most 1,000 characters.";
  return out;
}

export interface BalanceForm {
  as_of: string;
  not_due: string;
  days_1_30: string;
  days_31_60: string;
  days_61_90: string;
  days_90_plus: string;
  note: string;
}

export const EMPTY_BALANCE: Omit<BalanceForm, "as_of"> = {
  not_due: "",
  days_1_30: "",
  days_31_60: "",
  days_61_90: "",
  days_90_plus: "",
  note: "",
};

/** The balance the bands add up to (empty bands count as zero); null if one isn't a number. */
export function bandsTotal(form: Omit<BalanceForm, "as_of" | "note">): string | null {
  let total = 0n;
  for (const { key } of BANDS) {
    const v = cleanAmount(form[key]);
    if (!v) continue;
    if (!MONEY.test(v)) return null;
    const n = toMicro(v);
    if (n == null) return null;
    total += n;
  }
  return fromMicro(total, 2);
}

export type BalanceErrors = Partial<Record<keyof BalanceForm, string>>;

export function checkBalance(form: BalanceForm, today: string): BalanceErrors {
  const out: BalanceErrors = {};
  if (!/^\d{4}-\d{2}-\d{2}$/.test(form.as_of)) out.as_of = "Choose the balance's date.";
  else if (form.as_of > today) out.as_of = "The date can't be in the future.";
  for (const { key } of BANDS) {
    const v = cleanAmount(form[key]);
    if (!v) continue;
    if (!MONEY.test(v)) out[key] = "A shilling amount with at most 2 decimals.";
    else if (key !== "not_due" && v.startsWith("-"))
      out[key] = "Overdue amounts can't be negative.";
  }
  if (form.note.trim().length > 500) out.note = "At most 500 characters.";
  return out;
}

/** The request body for a balance: the bands, and the balance they add up to. */
export function balanceBody(form: BalanceForm): Schemas["CustomerBalanceRequest"] {
  const band = (k: keyof Ageing) => {
    const v = cleanAmount(form[k]);
    return v ? (roundTwo(v) ?? v) : "0.00";
  };
  return {
    as_of: form.as_of,
    balance: bandsTotal(form) ?? "0.00",
    not_due: band("not_due"),
    days_1_30: band("days_1_30"),
    days_31_60: band("days_31_60"),
    days_61_90: band("days_61_90"),
    days_90_plus: band("days_90_plus"),
    note: form.note.trim() || null,
  };
}

function roundTwo(v: string): string | null {
  const n = toMicro(v);
  return n == null ? null : fromMicro(n, 2);
}
