//! Supplier bill rules the screens share (plan `finance` phase 4.2; designs P1, P2): who may do
//! what, labels and tones, and the line figures as people read them. Amounts stay strings.

import type { Me } from "../../../api/client";
import { effectivePermissions } from "../../me/access";
import type { Bill, BillLine, BillMatch, BillStatus, LineDecision } from "./api";

export interface BillAccess {
  /** Bills and their lines: finance, the director, the auditor. */
  read: boolean;
  /** Enter, edit, submit, post and cancel: finance. */
  manage: boolean;
  /** Approve or send back accepted differences: the director. */
  approve: boolean;
}

export function billAccess(me: Me): BillAccess {
  const p = effectivePermissions(me);
  const manage = p.has("finance.manage");
  const approve = p.has("finance.approve");
  return { read: manage || approve || p.has("finance.read"), manage, approve };
}

export const BILL_STATUSES: BillStatus[] = [
  "draft",
  "awaiting_approval",
  "approved",
  "posted",
  "cancelled",
];

export function isBillStatus(v: unknown): v is BillStatus {
  return typeof v === "string" && (BILL_STATUSES as string[]).includes(v);
}

export const BILL_STATUS_LABEL: Record<BillStatus, string> = {
  draft: "Draft",
  awaiting_approval: "Awaiting approval",
  approved: "Approved",
  posted: "Posted",
  cancelled: "Cancelled",
};

export const BILL_STATUS_TONE: Record<BillStatus, string> = {
  draft: "bg-info-50 text-brand-700",
  awaiting_approval: "bg-warning-50 text-warning",
  approved: "bg-success-50 text-success",
  posted: "bg-success-50 text-success",
  cancelled: "bg-line/60 text-ink-muted",
};

export const MATCH_LABEL: Record<BillMatch, string> = {
  matched: "Matched",
  resolved: "Differences decided",
  undecided: "Differences to decide",
  held: "On hold",
  disputed: "Disputed",
};

export const MATCH_TONE: Record<BillMatch, string> = {
  matched: "bg-success-50 text-success",
  resolved: "bg-info-50 text-brand-700",
  undecided: "bg-warning-50 text-warning",
  held: "bg-warning-50 text-warning",
  disputed: "bg-danger-50 text-danger",
};

export const DECISION_LABEL: Record<LineDecision, string> = {
  accept: "Accept the supplier's figures (needs approval)",
  pay_received: "Pay for what was received only",
  hold: "Hold",
  dispute: "Dispute with the supplier",
};

/** "BILL-2026-00054", or "Draft bill" before posting. */
export function billLabel(b: Pick<Bill, "code" | "status">): string {
  return b.code ?? (b.status === "cancelled" ? "Cancelled bill" : "Draft bill");
}

export function lineDiffers(l: Pick<BillLine, "quantity_differs" | "price_differs">): boolean {
  return l.quantity_differs || l.price_differs;
}

/** What the line still needs before the bill can post, or null. */
export function lineProblem(l: BillLine): string | null {
  if (!lineDiffers(l)) return null;
  if (!l.decision) return "Decide this difference";
  if (l.decision === "hold") return "On hold";
  if (l.decision === "dispute") return "Disputed";
  return null;
}

/** Monday-to-Sunday week: the Sunday on or after `today` (`YYYY-MM-DD`). */
export function endOfWeek(today: string): string {
  const d = new Date(`${today}T00:00:00Z`);
  const add = (7 - d.getUTCDay()) % 7;
  d.setUTCDate(d.getUTCDate() + add);
  return d.toISOString().slice(0, 10);
}

export const BILL_ERROR: Record<string, string> = {
  BILL_EXCEPTIONS: "Decide every line that differs from the receipt first.",
  BILL_ON_HOLD: "A line is held or disputed. Change its decision when it's settled.",
  BILL_NEEDS_APPROVAL: "An accepted difference needs approval. Submit the bill.",
  NO_APPROVAL_NEEDED: "Nothing on this bill needs approval. Post it.",
  BILL_LINE_UNPRICED: "A line has no price. Enter the supplier's price.",
  BILL_ACCOUNTS: "An account the bill posts to is missing. Check the tax codes and accounts.",
  BILLED_ALREADY: "A receipt line went on another bill meanwhile. Reload the receipts.",
  DUPLICATE_SUPPLIER_INVOICE: "This supplier invoice is already on a bill.",
  TAX_SETTINGS_NOT_APPROVED:
    "No tax codes are approved yet. Finance proposes them in Settings and the director approves them.",
  PERIOD_CLOSED: "That month is closed. Choose a bill date in an open month.",
  SELF_APPROVAL: "You made this bill. Someone else with finance approval must decide it.",
  VERSION_CONFLICT: "This bill changed since you opened it. Reload to see the latest.",
  FORBIDDEN: "Your roles don't allow this.",
};
