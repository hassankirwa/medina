//! Month-end rules (plan `finance` phase 9; designs A1, A2, J3, STf): who may take which step,
//! the words and tones of statuses, the live Difference of a manual adjustment, and the summary
//! journals grouped by journal. Pure, so it is unit-tested. Money is whole cents in bigint.

import type { Me, Schemas } from "../../../api/client";
import { effectivePermissions } from "../../me/access";
import { amount } from "../finance";
import { cents, isAmount, normalizeAmount, text } from "../receipts/payments";

export type Period = Schemas["PeriodDto"];
export type PeriodView = Schemas["PeriodViewDto"];
export type PeriodStatus = Schemas["PeriodStatusDto"];
export type PeriodStep = Schemas["PeriodStepDto"];
export type CheckItem = Schemas["CheckItemDto"];
export type JournalSummary = Schemas["JournalSummaryDto"];
export type SummaryLine = Schemas["SummaryLineDto"];
export type FinanceExport = Schemas["FinanceExportDto"];
export type Adjustment = Schemas["ManualAdjustmentDto"];
export type AdjustmentStatus = Schemas["ManualAdjustmentStatusDto"];
export type AdjustmentStep = Schemas["ManualAdjustmentStepDto"];

export interface CloseAccess {
  /** Finance, the director, the auditor. */
  read: boolean;
  /** Finance: asks to close, makes, posts and cancels adjustments. */
  manage: boolean;
  /** The director: closes, sends back, re-opens, approves adjustments. */
  approve: boolean;
}

export function closeAccess(me: Me): CloseAccess {
  const p = effectivePermissions(me);
  const manage = p.has("finance.manage");
  const approve = p.has("finance.approve");
  return { read: manage || approve || p.has("finance.read"), manage, approve };
}

// ---- A1: periods ----

export const PERIOD_STATUS_LABEL: Record<PeriodStatus, string> = {
  open: "Open",
  closing: "Waiting to close",
  closed: "Closed",
};

export const PERIOD_STATUS_TONE: Record<PeriodStatus, string> = {
  open: "bg-brand-50 text-brand-700",
  closing: "bg-warning-50 text-warning",
  closed: "bg-slate-100 text-ink-subtle",
};

export const EVENT_LABEL: Record<string, string> = {
  close_requested: "Asked to close",
  closed: "Closed",
  sent_back: "Sent back",
  reopened: "Re-opened",
};

export const STEP_LABEL: Record<PeriodStep, string> = {
  "request-close": "Ask the director to close",
  close: "Close the month",
  "send-back": "Send back",
  reopen: "Re-open",
};

/** The blocking checks that fail: why the month can't close yet. */
export function blockers(checks: CheckItem[]): CheckItem[] {
  return checks.filter((c) => c.blocking && !c.ok);
}

/** The steps this person may take on the month now, in the order the screen shows them. */
export function periodSteps(view: PeriodView, access: CloseAccess, me: Me): PeriodStep[] {
  const p = view.period;
  switch (p.status) {
    case "open":
      return access.manage ? ["request-close"] : [];
    case "closing":
      if (!access.approve) return [];
      // The one who asked never closes; they may still send it back.
      return p.requested_by === me.user_id ? ["send-back"] : ["close", "send-back"];
    case "closed":
      return access.approve ? ["reopen"] : [];
  }
}

/** Whether the step needs a comment (send back) or a reason (re-open). */
export function stepNeedsComment(step: PeriodStep): boolean {
  return step === "send-back" || step === "reopen";
}

// ---- J3: manual adjustments ----

export const ADJUSTMENT_STATUSES: AdjustmentStatus[] = [
  "awaiting_approval",
  "approved",
  "posted",
  "rejected",
  "cancelled",
];

export function isAdjustmentStatus(v: unknown): v is AdjustmentStatus {
  return typeof v === "string" && (ADJUSTMENT_STATUSES as string[]).includes(v);
}

export const ADJUSTMENT_STATUS_LABEL: Record<AdjustmentStatus, string> = {
  awaiting_approval: "Waiting for approval",
  approved: "Approved, not posted",
  posted: "Posted",
  rejected: "Sent back",
  cancelled: "Cancelled",
};

export const ADJUSTMENT_STATUS_TONE: Record<AdjustmentStatus, string> = {
  awaiting_approval: "bg-warning-50 text-warning",
  approved: "bg-brand-50 text-brand-700",
  posted: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
  cancelled: "bg-slate-100 text-ink-subtle",
};

export const ADJUSTMENT_STEP_LABEL: Record<AdjustmentStep, string> = {
  approve: "Approve",
  reject: "Send back",
  post: "Post",
  cancel: "Cancel adjustment",
};

/** Approve and send back: the director, never the maker. Post: finance, never the approver.
 *  Cancel: finance, until posted. */
export function adjustmentSteps(a: Adjustment, access: CloseAccess, me: Me): AdjustmentStep[] {
  const out: AdjustmentStep[] = [];
  if (a.status === "awaiting_approval" && access.approve && a.created_by !== me.user_id)
    out.push("approve", "reject");
  if (a.status === "approved" && access.manage && a.decided_by !== me.user_id) out.push("post");
  if ((a.status === "awaiting_approval" || a.status === "approved") && access.manage)
    out.push("cancel");
  return out;
}

/** One line as typed: amounts are text until sent. */
export interface DraftLine {
  account_id: string;
  customer: { id: string; name: string } | null;
  supplier_id: string;
  description: string;
  debit: string;
  credit: string;
}

export const emptyLine = (): DraftLine => ({
  account_id: "",
  customer: null,
  supplier_id: "",
  description: "",
  debit: "",
  credit: "",
});

const typed = (v: string) => (isAmount(v) ? cents(v) : 0n);

export interface Totals {
  debits: string;
  credits: string;
  /** Debits less credits: "0.00" when it balances. */
  difference: string;
}

export function totals(lines: DraftLine[]): Totals {
  let d = 0n;
  let c = 0n;
  for (const l of lines) {
    d += typed(l.debit);
    c += typed(l.credit);
  }
  return { debits: text(d), credits: text(c), difference: text(d - c) };
}

/** STf: "Not balanced: debits KES 500.00, credits KES 400.00". */
export function notBalanced(t: Totals): string {
  return `Not balanced: debits KES ${amount(t.debits)}, credits KES ${amount(t.credits)}`;
}

/** What a line is missing, or null when it is ready. */
export function lineProblem(l: DraftLine, kind: string | undefined): string | null {
  const d = l.debit.trim();
  const c = l.credit.trim();
  if (!l.account_id) return "Choose an account";
  if ((d && !isAmount(d)) || (c && !isAmount(c))) return "Amounts are digits, two decimals";
  const dc = typed(d);
  const cc = typed(c);
  if (dc > 0n && cc > 0n) return "A debit or a credit, not both";
  if (dc === 0n && cc === 0n) return "Enter a debit or a credit";
  if (kind === "receivable" && !l.customer) return "A receivables line needs its customer";
  if (kind === "payable" && !l.supplier_id) return "A payables line needs its supplier";
  return null;
}

/** "Send for approval" is enabled only when this is true: every line ready, Difference 0.00. */
export function canSend(
  lines: DraftLine[],
  kindOf: (accountId: string) => string | undefined,
  description: string,
  branchId: string,
): boolean {
  return (
    lines.length >= 2 &&
    lines.length <= 200 &&
    !!branchId &&
    description.trim().length > 0 &&
    lines.every((l) => lineProblem(l, kindOf(l.account_id)) === null) &&
    cents(totals(lines).difference) === 0n
  );
}

/** The request body: amounts normalized, the side not used left out. */
export function adjustmentBody(
  lines: DraftLine[],
  kindOf: (accountId: string) => string | undefined,
) {
  return lines.map((l) => {
    const kind = kindOf(l.account_id);
    const debit = l.debit.trim() ? normalizeAmount(l.debit) : null;
    const credit = l.credit.trim() ? normalizeAmount(l.credit) : null;
    return {
      account_id: l.account_id,
      customer_id: kind === "receivable" ? (l.customer?.id ?? null) : null,
      supplier_id: kind === "payable" ? l.supplier_id || null : null,
      description: l.description.trim() || null,
      debit: debit && cents(debit) > 0n ? debit : null,
      credit: credit && cents(credit) > 0n ? credit : null,
    };
  });
}

/**
 * The adjustment a set-aside statement line starts: its money account on the side the money
 * moved (money in debits it, money out credits it), the other line left for finance to choose.
 */
export function linesFromStatement(amountText: string, moneyAccountId: string): DraftLine[] {
  const c = cents(amountText);
  const abs = text(c < 0n ? -c : c);
  const money: DraftLine = {
    ...emptyLine(),
    account_id: moneyAccountId,
    debit: c > 0n ? abs : "",
    credit: c < 0n ? abs : "",
  };
  const other: DraftLine = { ...emptyLine(), debit: c < 0n ? abs : "", credit: c > 0n ? abs : "" };
  return c < 0n ? [other, money] : [money, other];
}

// ---- A2: summary journals ----

export interface JournalGroup {
  journal_id: string;
  journal_code: string;
  journal_name: string;
  lines: SummaryLine[];
  debit: string;
  credit: string;
}

/** The summary's lines under their journal, with the journal's totals. */
export function byJournal(lines: SummaryLine[]): JournalGroup[] {
  const out: JournalGroup[] = [];
  for (const l of lines) {
    let g = out.find((x) => x.journal_id === l.journal_id);
    if (!g) {
      g = {
        journal_id: l.journal_id,
        journal_code: l.journal_code,
        journal_name: l.journal_name,
        lines: [],
        debit: "0.00",
        credit: "0.00",
      };
      out.push(g);
    }
    g.lines.push(l);
    g.debit = text(cents(g.debit) + cents(l.debit));
    g.credit = text(cents(g.credit) + cents(l.credit));
  }
  return out;
}

// ---- STf: the messages finance sees ----

export const CLOSE_ERROR: Record<string, string> = {
  CLOSE_CHECKS: "This month can't close yet: fix the checks marked in red first.",
  LATER_MONTH_CLOSED: "A later month is closed. Re-open the latest closed month first.",
  PERIOD_CLOSED: "That month is closed. Choose a date in an open month.",
  ENTRY_RULES:
    "The ledger refused a line: use active accounts, a customer on receivables lines and a supplier on payables lines.",
  ADJUSTMENT_JOURNAL: "The Adjustments journal (ADJ) is missing or inactive.",
  INVALID_STATE: "This was already decided. Reload to see the latest.",
  VERSION_CONFLICT: "This changed since you opened it. Reload to see the latest.",
  SELF_APPROVAL: "Someone else must take this step: you took the one before.",
  FORBIDDEN: "Your roles don't allow this.",
  NOT_FOUND: "This adjustment doesn't exist.",
};

/** STf: a posted entry never changes. */
export const POSTED_IS_FINAL = "Posted entries can't be edited. Reverse it instead.";
