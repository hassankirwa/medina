//! Customer payment rules the screens share (plan `finance` phase 5.3; designs F5, F5s, F5c,
//! F6): who may do what, labels and tones, money worked in whole cents, the oldest-first
//! allocation the API applies, and the entry a payment will post. Amounts stay strings; never
//! a float.

import type { Me } from "../../../api/client";
import type { FinanceAccount } from "../finance";
import type { OpenInvoice, PaymentMethod, PaymentStatus } from "./paymentsApi";

export interface PaymentAccess {
  /** The payments list and details: finance, the director, the auditor. */
  read: boolean;
  /** Record with allocation, re-allocate and reverse: finance. */
  manage: boolean;
  /** Take a payment at a branch counter: these branches (`finance.counter`). */
  counterBranches: string[];
}

export function paymentAccess(me: Me): PaymentAccess {
  const org = new Set(me.organization_permissions);
  const manage = org.has("finance.manage");
  const read = manage || org.has("finance.read") || org.has("finance.approve");
  // A branch permission: the counter takes payments at the branches it is granted at.
  const counterBranches = me.branches
    .filter((b) => b.branch.active && b.permissions.includes("finance.counter"))
    .map((b) => b.branch.id);
  return { read, manage, counterBranches };
}

/** The branch a counter payment is taken at: the working branch, else the only one. */
export function counterBranch(me: Me, access: PaymentAccess): string | null {
  if (me.working_branch_id && access.counterBranches.includes(me.working_branch_id))
    return me.working_branch_id;
  return access.counterBranches.length === 1 ? access.counterBranches[0]! : null;
}

export const METHODS: PaymentMethod[] = ["mpesa", "bank_transfer", "cash", "cheque"];
/** The counter takes cash and M-Pesa (design F5c phone); the desktop counter all four. */
export const COUNTER_METHODS: PaymentMethod[] = ["cash", "mpesa", "bank_transfer", "cheque"];

export function isMethod(v: unknown): v is PaymentMethod {
  return typeof v === "string" && (METHODS as string[]).includes(v);
}

export const METHOD_LABEL: Record<PaymentMethod, string> = {
  mpesa: "M-Pesa",
  bank_transfer: "Bank transfer",
  cash: "Cash",
  cheque: "Cheque",
};

/** What the reference field is called for each method; cash has none. */
export const REFERENCE_LABEL: Record<PaymentMethod, string | null> = {
  mpesa: "M-Pesa code",
  bank_transfer: "Bank reference",
  cash: null,
  cheque: "Cheque no.",
};

export const PAYMENT_STATUSES: PaymentStatus[] = [
  "allocated",
  "part_allocated",
  "on_account",
  "refunded",
  "reversed",
];

export function isPaymentStatus(v: unknown): v is PaymentStatus {
  return typeof v === "string" && (PAYMENT_STATUSES as string[]).includes(v);
}

export const PAYMENT_STATUS_LABEL: Record<PaymentStatus, string> = {
  allocated: "Allocated",
  part_allocated: "Part allocated",
  on_account: "On account",
  refunded: "Refunded",
  reversed: "Reversed",
};

export const PAYMENT_STATUS_TONE: Record<PaymentStatus, string> = {
  allocated: "bg-success-50 text-success",
  part_allocated: "bg-info-50 text-brand-700",
  on_account: "bg-warning-50 text-warning",
  refunded: "bg-line/60 text-ink-muted",
  reversed: "bg-line/60 text-ink-muted",
};

export const PAYMENT_ERROR: Record<string, string> = {
  DUPLICATE_REFERENCE: "This reference is already recorded.",
  PAYMENT_ACCOUNTS:
    "This branch has no account for that method yet. Finance sets up the journals first.",
  PAYMENT_HAS_REFUND:
    "This payment has a refund. Stop the refund, or record that it came back, first.",
  ALREADY_REVERSED: "This payment is already reversed.",
  INVALID_STATE: "A reversed payment can't be re-allocated.",
  PERIOD_CLOSED: "That month is closed. Choose a date in an open month.",
  VERSION_CONFLICT: "This payment changed since you opened it. Reload to see the latest.",
  FORBIDDEN: "Your roles don't allow this.",
  NOT_FOUND: "This payment doesn't exist, or it's at a branch you don't reach.",
  SELF_APPROVAL: "Someone else must take this step: you took the one before.",
  IMPORT_NEEDS_APPROVAL: "The director approves the file before it is applied.",
  NOTHING_TO_APPLY: "No row of this file can be brought in.",
  INVOICE_ALREADY_IMPORTED: "An invoice in this file was brought in already. Check the file again.",
  OPENING_ACCOUNTS: "The opening balances account or the Adjustments journal is missing.",
};

// ---- money: whole cents in bigint ----

const AMOUNT = /^\d{1,12}(\.\d{0,2})?$/;

/** Whether the text is an amount people may type: digits, at most two decimals. */
export function isAmount(v: string): boolean {
  return AMOUNT.test(v.replace(/,/g, "").trim());
}

/** "12,400.5" → "12400.50"; null when it isn't an amount. */
export function normalizeAmount(v: string): string | null {
  const t = v.replace(/,/g, "").trim();
  return AMOUNT.test(t) ? text(cents(t)) : null;
}

export function cents(v: string): bigint {
  const t = v.replace(/,/g, "").trim();
  const neg = t.startsWith("-");
  const [int = "0", frac = ""] = (neg ? t.slice(1) : t).split(".");
  const c = BigInt(int || "0") * 100n + BigInt((frac + "00").slice(0, 2));
  return neg ? -c : c;
}

export function text(c: bigint): string {
  const neg = c < 0n;
  const a = neg ? -c : c;
  return `${neg ? "-" : ""}${a / 100n}.${String(a % 100n).padStart(2, "0")}`;
}

export function plus(...values: string[]): string {
  return text(values.reduce((t, v) => t + cents(v || "0"), 0n));
}

export function minus(a: string, b: string): string {
  return text(cents(a) - cents(b));
}

export function isZero(v: string): boolean {
  return cents(v) === 0n;
}

// ---- allocation ----

export interface Allocation {
  line_id: string;
  /** `0.00` text, as typed and normalised. */
  amount: string;
}

/** Oldest first, as the API does: each invoice takes what it owes until the money runs out. */
export function oldestFirst(total: string, invoices: OpenInvoice[]): Record<string, string> {
  let left = cents(total);
  const out: Record<string, string> = {};
  for (const i of invoices) {
    const owed = cents(i.balance_due);
    const take = left <= 0n ? 0n : owed < left ? owed : left;
    out[i.line_id] = text(take);
    left -= take;
  }
  return out;
}

export interface AllocationCheck {
  /** Matched to invoices. */
  allocated: string;
  /** What is left over: it stays on account. */
  onAccount: string;
  /** Invoice line id → why its amount is refused. */
  errors: Record<string, string>;
  /** More is allocated than the payment brings. */
  over: boolean;
}

/** Checks a typed allocation against the payment and what each invoice owes. */
export function checkAllocation(
  total: string,
  invoices: OpenInvoice[],
  typed: Record<string, string>,
): AllocationCheck {
  const errors: Record<string, string> = {};
  let used = 0n;
  for (const i of invoices) {
    const raw = typed[i.line_id] ?? "";
    if (raw.trim() === "") continue;
    if (!isAmount(raw)) {
      errors[i.line_id] = "Type an amount, such as 1,250.00";
      continue;
    }
    const c = cents(raw);
    if (c > cents(i.balance_due)) errors[i.line_id] = `More than ${i.document} owes`;
    used += c;
  }
  const t = cents(total);
  return {
    allocated: text(used),
    onAccount: text(t - used > 0n ? t - used : 0n),
    errors,
    over: used > t,
  };
}

/** The allocation the API is sent: invoices given more than nothing, in the list's order. */
export function allocationsOf(
  invoices: OpenInvoice[],
  typed: Record<string, string>,
): Allocation[] {
  return invoices
    .map((i) => ({ line_id: i.line_id, amount: normalizeAmount(typed[i.line_id] ?? "") ?? "" }))
    .filter((a) => a.amount !== "" && cents(a.amount) > 0n);
}

/** "44 d overdue" for an invoice due before `today`; null when not yet due. */
export function overdueLabel(due: string | null | undefined, today: string): string | null {
  if (!due || due >= today) return null;
  const days = Math.round(
    (Date.parse(`${today}T00:00:00Z`) - Date.parse(`${due}T00:00:00Z`)) / 86_400_000,
  );
  return `${days} d overdue`;
}

// ---- the entry a payment posts ----

export interface PreviewLine {
  account: string;
  partner: string | null;
  note: string | null;
  debit: string | null;
  credit: string | null;
}

/** The money account a method debits: M-Pesa, the bank, or the branch's cash till. */
export function moneyAccount(
  accounts: FinanceAccount[],
  method: PaymentMethod,
  branchId: string | null,
): FinanceAccount | undefined {
  const kind = method === "mpesa" ? "mpesa" : method === "cash" ? "cash" : "bank";
  return accounts.find(
    (a) => a.active && a.kind === kind && (kind !== "cash" || a.branch_id === branchId),
  );
}

/** The lines a payment will post, as the API builds them (codes are the sample chart's). */
export function previewLines(p: {
  accounts: FinanceAccount[];
  method: PaymentMethod;
  branchId: string | null;
  customer: string;
  amount: string;
  withholding: { number: string; amount: string } | null;
  matchedTo: number;
}): PreviewLine[] {
  const named = (a: FinanceAccount | undefined, fallback: string) =>
    a ? `${a.code} ${a.name}` : fallback;
  const money = moneyAccount(p.accounts, p.method, p.branchId);
  const withheld = p.accounts.find((a) => a.code === "1150");
  const receivable = p.accounts.find((a) => a.kind === "receivable");
  const total = plus(p.amount, p.withholding?.amount ?? "0");
  return [
    {
      account: named(money, METHOD_LABEL[p.method]),
      partner: null,
      note: null,
      debit: p.amount,
      credit: null,
    },
    ...(p.withholding
      ? [
          {
            account: named(withheld, "VAT withheld by customers"),
            partner: p.customer,
            note: `certificate ${p.withholding.number || "…"}`,
            debit: p.withholding.amount,
            credit: null,
          },
        ]
      : []),
    {
      account: named(receivable, "Receivables control"),
      partner: p.customer,
      note:
        p.matchedTo === 0
          ? "on account"
          : `matched to ${p.matchedTo} ${p.matchedTo === 1 ? "invoice" : "invoices"}`,
      debit: null,
      credit: total,
    },
  ];
}
