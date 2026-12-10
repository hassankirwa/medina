//! Sales invoices and credit notes, the rules the screens share (plan `finance` phase 7; designs
//! F1–F4): who sees and does what, status words and colours, VAT by code, and the API's error
//! codes in plain words. Amounts arrive as decimal strings and are added as cents.

import type { Me, Schemas } from "../../../api/client";
import { effectivePermissions } from "../../me/access";

export type InvoiceSummary = Schemas["InvoiceSummaryDto"];
export type Invoice = Schemas["InvoiceDto"];
export type InvoiceLine = Schemas["InvoiceLineDto"];
export type InvoiceStatus = Schemas["InvoiceStatusDto"];
export type ReadyDelivery = Schemas["ReadyDeliveryDto"];
export type BulkIssueResult = Schemas["BulkIssueResultDto"];
export type CreditNote = Schemas["CreditNoteDto"];
export type CreditNoteStatus = Schemas["CreditNoteStatusDto"];
export type CreditReason = Schemas["CreditReasonDto"];
export type CreditNoteStep = Schemas["CreditNoteStepDto"];

export interface InvoiceAccess {
  /** Lists, invoices and their PDFs: finance, the director, the auditor. */
  read: boolean;
  /** Generate, issue and cancel: finance. */
  manage: boolean;
}

export function invoiceAccess(me: Me): InvoiceAccess {
  const p = effectivePermissions(me);
  const manage = p.has("finance.manage");
  return { read: manage || p.has("finance.read") || p.has("finance.approve"), manage };
}

export interface CreditAccess {
  /** Every credit note (finance readers) or their sites' (a raiser). */
  read: boolean;
  /** Raise a note: finance for any reason, a sales supervisor for damage or short delivery. */
  raise: boolean;
  /** Finance: any reason, every site. */
  finance: boolean;
  /** The director: approves or sends back, never their own. */
  approve: boolean;
  /** Branches where this person raises notes (a supervisor's). */
  raiseBranches: string[];
}

export function creditAccess(me: Me): CreditAccess {
  const p = new Set(me.organization_permissions);
  const finance = p.has("finance.manage");
  const raiseBranches = me.branches
    .filter((b) => b.permissions.includes("finance.credit_note.raise"))
    .map((b) => b.branch.id);
  const reader = finance || p.has("finance.read") || p.has("finance.approve");
  return {
    read: reader || raiseBranches.length > 0,
    raise: finance || raiseBranches.length > 0,
    finance,
    approve: p.has("finance.approve"),
    raiseBranches,
  };
}

export const INVOICE_STATUSES: InvoiceStatus[] = ["draft", "issued", "cancelled", "reversed"];

export function isInvoiceStatus(v: unknown): v is InvoiceStatus {
  return typeof v === "string" && (INVOICE_STATUSES as string[]).includes(v);
}

export const INVOICE_STATUS_LABEL: Record<InvoiceStatus, string> = {
  draft: "Draft",
  issued: "Issued",
  cancelled: "Cancelled",
  reversed: "Reversed",
};

export const INVOICE_STATUS_TONE: Record<InvoiceStatus, string> = {
  draft: "bg-warning-50 text-warning",
  issued: "bg-success-50 text-success",
  cancelled: "bg-line text-ink-subtle",
  reversed: "bg-danger-50 text-danger",
};

/** "INV-00042", or "Draft" before it has a number. */
export function invoiceLabel(i: { code?: string | null }): string {
  return i.code ?? "Draft";
}

export const orderRef = (n: number) => `SO-${String(n).padStart(5, "0")}`;

/** Paid, part paid or unpaid, from the balance still due on an issued invoice. */
export function paymentState(i: Pick<InvoiceSummary, "status" | "gross" | "balance_due">) {
  if (i.status !== "issued" || i.balance_due == null) return null;
  const due = cents(i.balance_due);
  if (due <= 0) return { label: "Paid", tone: "bg-success-50 text-success" };
  if (due < cents(i.gross)) return { label: "Part paid", tone: "bg-brand-50 text-brand-700" };
  return { label: "Unpaid", tone: "bg-line text-ink" };
}

export function cents(v: string | null | undefined): number {
  if (!v) return 0;
  const neg = v.trim().startsWith("-");
  const [whole = "0", frac = ""] = v.replace("-", "").trim().split(".");
  const c = Number(whole) * 100 + Number((frac + "00").slice(0, 2));
  return neg ? -c : c;
}

export function fromCents(c: number): string {
  const neg = c < 0;
  const a = Math.abs(c);
  return `${neg ? "-" : ""}${Math.floor(a / 100)}.${String(a % 100).padStart(2, "0")}`;
}

export interface VatRow {
  code: string;
  rate: string | null;
  net: string;
  vat: string;
}

/** VAT by tax code, in the order the codes first appear. */
export function vatByCode(
  lines: Array<{ tax_code: string; tax_rate?: string | null; net: string; vat: string }>,
): VatRow[] {
  const rows = new Map<string, { rate: string | null; net: number; vat: number }>();
  for (const l of lines) {
    const r = rows.get(l.tax_code) ?? { rate: l.tax_rate ?? null, net: 0, vat: 0 };
    r.net += cents(l.net);
    r.vat += cents(l.vat);
    rows.set(l.tax_code, r);
  }
  return [...rows].map(([code, r]) => ({
    code,
    rate: r.rate,
    net: fromCents(r.net),
    vat: fromCents(r.vat),
  }));
}

export const CREDIT_STATUSES: CreditNoteStatus[] = [
  "draft",
  "awaiting_approval",
  "sent_back",
  "posted",
  "cancelled",
  "reversed",
];

export function isCreditStatus(v: unknown): v is CreditNoteStatus {
  return typeof v === "string" && (CREDIT_STATUSES as string[]).includes(v);
}

export const CREDIT_STATUS_LABEL: Record<CreditNoteStatus, string> = {
  draft: "Draft",
  awaiting_approval: "Awaiting approval",
  sent_back: "Sent back",
  posted: "Posted",
  cancelled: "Cancelled",
  reversed: "Reversed",
};

export const CREDIT_STATUS_TONE: Record<CreditNoteStatus, string> = {
  draft: "bg-line text-ink",
  awaiting_approval: "bg-warning-50 text-warning",
  sent_back: "bg-danger-50 text-danger",
  posted: "bg-success-50 text-success",
  cancelled: "bg-line text-ink-subtle",
  reversed: "bg-line text-ink-subtle",
};

export const REASON_LABEL: Record<CreditReason, string> = {
  damage: "Damaged goods",
  short_delivery: "Short delivery",
  price_correction: "Price correction",
};

/** The reasons this person may give: a supervisor only damage and short delivery (Q2). */
export function reasonsFor(a: CreditAccess): CreditReason[] {
  return a.finance
    ? ["damage", "short_delivery", "price_correction"]
    : ["damage", "short_delivery"];
}

export const creditsUnits = (r: CreditReason) => r !== "price_correction";

export const CREDIT_STEP_LABEL: Record<CreditNoteStep, string> = {
  submit: "Submit for approval",
  approve: "Approve and post",
  send_back: "Send back",
  cancel: "Cancel",
};

/** The steps this person may take on a note now. */
export function creditSteps(n: CreditNote, a: CreditAccess, me: Me): CreditNoteStep[] {
  const maker = n.created_by === me.user_id;
  const out: CreditNoteStep[] = [];
  if ((n.status === "draft" || n.status === "sent_back") && maker) out.push("submit");
  if (n.status === "awaiting_approval" && a.approve && !maker) out.push("approve", "send_back");
  if (n.status !== "posted" && n.status !== "cancelled" && (maker || a.finance)) out.push("cancel");
  return out;
}

export const INVOICE_ERROR: Record<string, string> = {
  FORBIDDEN: "Your roles don't allow this.",
  VERSION_CONFLICT: "This changed since you opened it. Reload to see the latest.",
  INVALID_STATE: "This can't be done in its current state. Reload to see the latest.",
  TAX_SETTINGS_NOT_APPROVED:
    "No tax codes are approved yet. Finance proposes them and the director approves them.",
  INVOICING_SETTINGS_NOT_APPROVED:
    "Invoicing settings aren't approved yet. Set them in Finance → Settings → Invoicing.",
  INVOICE_RULES: "This invoice breaks an invoicing rule. Reload to see the latest.",
  INVOICE_TAX: "A product has no tax code. Give it one in the invoicing settings.",
  OPENING_INVOICES_REQUIRED:
    "Import the customer's opening invoices before issuing their first invoice.",
  PERIOD_CLOSED: "That month is closed. Re-open it or issue in an open month.",
  INVOICE_ACCOUNTS: "The receivable, sales or VAT account is missing from the account mapping.",
  CREDIT_EXCEEDS_INVOICE: "That is more than is left to credit on this invoice line.",
  SELF_APPROVAL: "You raised this credit note. Another director approves it.",
  SELLER_DETAILS_MISSING:
    "The seller's registered name and KRA PIN aren't approved yet. Add them in Finance → Settings → Tax.",
  INVOICE_HAS_CREDIT_NOTES:
    "This invoice has credit notes. Cancel them, or reverse the posted ones, before reversing it.",
};

/** The most invoices one bulk issue request takes (the API refuses more). */
export const BULK_ISSUE_MAX = 100;

/** `items` in runs of at most `size`, in order. */
export function chunked<T>(items: T[], size = BULK_ISSUE_MAX): T[][] {
  const out: T[][] = [];
  for (let i = 0; i < items.length; i += size) out.push(items.slice(i, i + size));
  return out;
}

/**
 * Issues `invoices` in runs of 100, one after the other, each under its own key (`key-0`,
 * `key-1`, …; the key itself when one run is enough) so a retry replays the runs already done,
 * and returns every run's results in order.
 */
export async function issueInRuns<I>(
  invoices: I[],
  key: string,
  send: (run: I[], key: string) => Promise<BulkIssueResult[]>,
): Promise<BulkIssueResult[]> {
  const runs = chunked(invoices);
  const results: BulkIssueResult[] = [];
  for (const [i, run] of runs.entries()) {
    results.push(...(await send(run, runs.length === 1 ? key : `${key}-${i}`)));
  }
  return results;
}
