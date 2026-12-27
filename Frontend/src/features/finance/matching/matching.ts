//! M-Pesa and bank matching rules the screens share (plan `finance` phase 6; designs F7, F8):
//! queue order and counts, what each match reason means to a person, which actions a line
//! offers, and the cheque register's stages. Money stays in strings; sums are whole cents.

import { cents, normalizeAmount, text } from "../receipts/payments";
import type {
  Cheque,
  LineStatus,
  MatchReason,
  StatementLine,
  StatementSource,
} from "./matchingApi";

export type Queue =
  "suggested" | "unmatched" | "matched" | "transfer" | "refund" | "set_aside" | "bounced";

/** The queues in the order people work them: what needs a decision first. */
export const QUEUES: Queue[] = [
  "suggested",
  "unmatched",
  "matched",
  "transfer",
  "refund",
  "set_aside",
  "bounced",
];

export const QUEUE_LABEL: Record<Queue, string> = {
  suggested: "Suggested",
  unmatched: "Unmatched",
  matched: "Matched",
  transfer: "Between our accounts",
  refund: "Refunds sent",
  set_aside: "Set aside",
  bounced: "Bounced",
};

export const STATUS_TONE: Record<LineStatus, string> = {
  suggested: "bg-warning-50 text-warning",
  unmatched: "bg-danger-50 text-danger",
  matched: "bg-success-50 text-success",
  transfer: "bg-success-50 text-success",
  refund: "bg-success-50 text-success",
  set_aside: "bg-surface text-ink-subtle",
  bounced: "bg-danger-50 text-danger",
};

export const REASON_LABEL: Record<MatchReason, string> = {
  reference: "Same reference as a recorded payment",
  account_ref: "Account number is the customer's code",
  code_in_details: "Customer code in the bank details",
  phone: "Payer's phone is a customer contact",
  name: "Customer's name in the bank details",
  bounce: "Returns a cheque the customer paid with",
  by_hand: "Matched by hand",
};

export const SOURCE_LABEL: Record<StatementSource, string> = {
  mpesa: "M-Pesa",
  bank: "Bank",
};

export const MATCHING_ERROR: Record<string, string> = {
  INVALID_STATE: "This line was already decided. Reload to see the latest.",
  VERSION_CONFLICT: "This line changed since you opened it. Reload to see the latest.",
  NOT_MONEY_IN: "Money out is never a customer payment. Set it aside, or confirm the bounce.",
  NOT_A_BOUNCE: "No cheque was found for this line.",
  NOT_BANKED: "Bank the cheque before it clears.",
  DUPLICATE_REFERENCE:
    "A payment with this reference is already recorded for another customer or amount. Record it from Payments if it is a different one.",
  PAYMENT_ALREADY_MATCHED: "That payment already stands for another statement line.",
  PERIOD_CLOSED: "That month is closed: the line's date is in a closed month.",
  PAYMENT_ACCOUNTS: "This journal has no money account yet. Finance sets up the journals first.",
  FORBIDDEN: "Your roles don't allow this.",
  NOT_FOUND: "This line doesn't exist.",
  PAYLOAD_TOO_LARGE: "The file is over 10 MB.",
  LINE_PARTLY_MATCHED:
    "Part of this line already stands as customers' payments. Split what is still open.",
  SPLIT_NOT_WHOLE: "The parts must add up to what is open on the line.",
};

/** Lines and money per queue. */
export function queueCounts(
  lines: StatementLine[],
): Record<Queue, { count: number; total: string }> {
  const out = Object.fromEntries(QUEUES.map((q) => [q, { count: 0, cents: 0n }])) as Record<
    Queue,
    { count: number; cents: bigint }
  >;
  for (const l of lines) {
    const q = out[l.status as Queue];
    q.count += 1;
    q.cents += cents(l.amount);
  }
  return Object.fromEntries(
    QUEUES.map((q) => [q, { count: out[q].count, total: text(out[q].cents) }]),
  ) as Record<Queue, { count: number; total: string }>;
}

export function isMoneyIn(l: Pick<StatementLine, "amount">): boolean {
  return !l.amount.startsWith("-") && cents(l.amount) > 0n;
}

export type LineAction = "confirm" | "match" | "bounce" | "set_aside";

/** What finance may do with a line: open lines only; money out is never matched. */
export function lineActions(l: StatementLine, manage: boolean): LineAction[] {
  if (!manage || (l.status !== "suggested" && l.status !== "unmatched")) return [];
  // What is open of a reopened split goes to customers again; nothing else.
  if (partlyMatched(l)) return ["match"];
  if (l.reason === "bounce" && l.status === "suggested") return ["bounce", "set_aside"];
  if (!isMoneyIn(l)) return ["set_aside"];
  return l.status === "suggested" && l.customer_id
    ? ["confirm", "match", "set_aside"]
    : ["match", "set_aside"];
}

/** Some of the line already stands as live split parts. */
export function partlyMatched(l: Pick<StatementLine, "parts">): boolean {
  return (l.parts ?? []).some((p) => !p.undone_at);
}

export interface SplitRow {
  customerId: string | null;
  amount: string;
}

/**
 * Checks a split of `open` (the line's open amount): each customer once with an amount above
 * zero, adding up exactly; at least `min` rows. `left` is what is still to assign.
 */
export function checkSplit(
  rows: SplitRow[],
  open: string,
  min: number,
): { left: string; errors: string[]; parts: Array<{ customer_id: string; amount: string }> } {
  const errors: string[] = [];
  let total = 0n;
  const seen = new Set<string>();
  const parts: Array<{ customer_id: string; amount: string }> = [];
  rows.forEach((r, i) => {
    const n = i + 1;
    const a = normalizeAmount(r.amount);
    if (!r.customerId) errors.push(`Row ${n}: choose the customer.`);
    else if (seen.has(r.customerId))
      errors.push(`Row ${n}: that customer is already in the split.`);
    else seen.add(r.customerId);
    if (!a || cents(a) <= 0n) errors.push(`Row ${n}: enter an amount above 0.00.`);
    else total += cents(a);
    if (r.customerId && a && cents(a) > 0n) parts.push({ customer_id: r.customerId, amount: a });
  });
  if (rows.length < min) errors.push(`Split between at least ${min} customers.`);
  const left = cents(open) - total;
  if (left !== 0n)
    errors.push(
      left > 0n
        ? `KES ${text(left)} is still to assign.`
        : `The parts are KES ${text(-left)} over the line.`,
    );
  return { left: text(left), errors, parts };
}

/** Who paid, as the statement says: the name and the phone when there are both. */
export function payer(l: Pick<StatementLine, "payer_name" | "payer_phone">): string | null {
  const parts = [l.payer_name, l.payer_phone].filter((x): x is string => !!x);
  return parts.length ? parts.join(" · ") : null;
}

export type ChequeStage = "received" | "banked" | "cleared" | "bounced" | "reversed";

type ChequeSteps = Pick<Cheque, "banked_on" | "cleared_on" | "bounced_at"> &
  Partial<Pick<Cheque, "reversed_at" | "reversal_kind">>;

/** Only a reversal of kind `bounced` is a bounced cheque; one entered in error is "reversed". */
export function chequeStage(c: ChequeSteps): ChequeStage {
  if (c.bounced_at || c.reversal_kind === "bounced") return "bounced";
  if (c.reversed_at) return "reversed";
  if (c.cleared_on) return "cleared";
  if (c.banked_on) return "banked";
  return "received";
}

export const STAGE_LABEL: Record<ChequeStage, string> = {
  received: "Received",
  banked: "Banked",
  cleared: "Cleared",
  bounced: "Bounced",
  reversed: "Reversed (entered in error)",
};

export const STAGE_TONE: Record<ChequeStage, string> = {
  received: "bg-info-50 text-brand-700",
  banked: "bg-warning-50 text-warning",
  cleared: "bg-success-50 text-success",
  bounced: "bg-danger-50 text-danger",
  reversed: "bg-line text-ink",
};

/** The next step a cheque takes, if any. */
export function nextChequeStep(c: ChequeSteps) {
  const stage = chequeStage(c);
  return stage === "received" ? "banked" : stage === "banked" ? "cleared" : null;
}

/** Journals a statement can be imported into, for a source. */
export function statementJournals<T extends { kind: string; active: boolean }>(
  journals: T[],
  source: StatementSource,
): T[] {
  return journals.filter((j) => j.active && j.kind === source);
}
