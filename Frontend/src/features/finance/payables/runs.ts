//! Payment run and supplier ageing rules the screens share (plan `finance` phase 4.4; designs
//! P3, P3p, P4): who may do what, labels and tones, bills grouped by supplier, and sums worked
//! in whole cents. Amounts stay strings; never a float.

import type { Me } from "../../../api/client";
import { effectivePermissions } from "../../me/access";
import type { AgeingRow, PayableBill, PaymentRun, RunStatus } from "./runsApi";

export interface RunAccess {
  /** Runs, ageing, statement check: finance, the director, the auditor. */
  read: boolean;
  /** Propose, cancel and mark paid: finance. */
  manage: boolean;
  /** Approve or send back: the director. */
  approve: boolean;
}

export function runAccess(me: Me): RunAccess {
  const p = effectivePermissions(me);
  const manage = p.has("finance.manage");
  const approve = p.has("finance.approve");
  return { read: manage || approve || p.has("finance.read"), manage, approve };
}

export const RUN_STATUSES: RunStatus[] = [
  "awaiting_approval",
  "approved",
  "paid",
  "rejected",
  "cancelled",
];

export function isRunStatus(v: unknown): v is RunStatus {
  return typeof v === "string" && (RUN_STATUSES as string[]).includes(v);
}

export const RUN_STATUS_LABEL: Record<RunStatus, string> = {
  awaiting_approval: "Awaiting approval",
  approved: "Approved",
  paid: "Paid",
  rejected: "Sent back",
  cancelled: "Cancelled",
};

export const RUN_STATUS_TONE: Record<RunStatus, string> = {
  awaiting_approval: "bg-warning-50 text-warning",
  approved: "bg-info-50 text-brand-700",
  paid: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
  cancelled: "bg-line/60 text-ink-muted",
};

// ---- money: whole cents in bigint ----

function cents(v: string): bigint {
  const neg = v.startsWith("-");
  const [int = "0", frac = ""] = (neg ? v.slice(1) : v).split(".");
  const c = BigInt(int || "0") * 100n + BigInt((frac + "00").slice(0, 2));
  return neg ? -c : c;
}

function text(c: bigint): string {
  const neg = c < 0n;
  const a = neg ? -c : c;
  return `${neg ? "-" : ""}${a / 100n}.${String(a % 100n).padStart(2, "0")}`;
}

/** The sum of `0.00` amounts, as `0.00`. */
export function sum(values: string[]): string {
  return text(values.reduce((t, v) => t + cents(v), 0n));
}

/** Whether a `0.00` amount is above, at or below zero. */
export function sign(v: string): -1 | 0 | 1 {
  const c = cents(v);
  return c > 0n ? 1 : c < 0n ? -1 : 0;
}

export interface SupplierGroup {
  supplier_id: string;
  supplier_name: string;
  bills: PayableBill[];
  total: string;
}

/** Bills grouped by supplier, by name; each group's bills in the order given. */
export function bySupplier(bills: PayableBill[]): SupplierGroup[] {
  const groups = new Map<string, SupplierGroup>();
  for (const b of bills) {
    const g = groups.get(b.supplier_id) ?? {
      supplier_id: b.supplier_id,
      supplier_name: b.supplier_name,
      bills: [],
      total: "0.00",
    };
    g.bills.push(b);
    g.total = sum([g.total, b.balance_due]);
    groups.set(b.supplier_id, g);
  }
  return [...groups.values()].sort((a, b) => a.supplier_name.localeCompare(b.supplier_name));
}

/** "2 suppliers · 4 bills". */
export function runCount(suppliers: number, bills: number): string {
  const n = (k: number, one: string) => `${k} ${one}${k === 1 ? "" : "s"}`;
  return `${n(suppliers, "supplier")} · ${n(bills, "bill")}`;
}

export function billCount(run: Pick<PaymentRun, "suppliers">): number {
  return run.suppliers.reduce((t, s) => t + s.bills.length, 0);
}

/** Whether the caller proposed the run: they never approve it. */
export function proposedBy(run: Pick<PaymentRun, "proposed_by">, me: Pick<Me, "user_id">) {
  return run.proposed_by === me.user_id;
}

export type AgeingBand = "not_due" | "days_1_30" | "days_31_60" | "days_61_90" | "over_90";

export const AGEING_BANDS: Array<[AgeingBand, string]> = [
  ["not_due", "Not due"],
  ["days_1_30", "1–30"],
  ["days_31_60", "31–60"],
  ["days_61_90", "61–90"],
  ["over_90", "Over 90"],
];

/** The table's total row: each band, the unallocated and the balance summed. */
export function ageingTotals(
  rows: Array<Pick<AgeingRow, AgeingBand | "unallocated" | "balance">>,
): Record<AgeingBand | "unallocated" | "balance", string> {
  const col = (k: AgeingBand | "unallocated" | "balance") => sum(rows.map((r) => r[k]));
  return {
    not_due: col("not_due"),
    days_1_30: col("days_1_30"),
    days_31_60: col("days_31_60"),
    days_61_90: col("days_61_90"),
    over_90: col("over_90"),
    unallocated: col("unallocated"),
    balance: col("balance"),
  };
}

/** A statement balance as typed: `12,500.00`, `-300`, or empty; null when it isn't an amount. */
export function statementAmount(typed: string): string | null {
  const t = typed.replace(/[,\s]/g, "");
  if (t === "") return "";
  return /^-?\d{1,12}(\.\d{1,2})?$/.test(t) ? t : null;
}

export const RUN_ERROR: Record<string, string> = {
  NOTHING_DUE: "No posted bill is owed by that date, or every one is on another run.",
  ON_ANOTHER_RUN: "A bill went on another run meanwhile. Reload the bills.",
  RUN_NEEDS_APPROVAL: "The director approves the run before it is paid.",
  RUN_BALANCE_CHANGED:
    "A bill no longer owes what the run pays. Cancel this run and propose a new one.",
  RUN_NOT_PAID: "The remittance advice is ready once the run is paid.",
  SELF_APPROVAL: "You proposed or approved this run. Someone else must take this step (four eyes).",
  INVALID_STATE: "This run has moved on. Reload to see where it is.",
  VERSION_CONFLICT: "This run changed since you opened it. Reload to see the latest.",
  PERIOD_CLOSED: "That month is closed. Choose a pay date in an open month.",
  FORBIDDEN: "Your roles don't allow this.",
};
