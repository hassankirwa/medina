//! Finance module rules the screens share (plan `finance`; ADR 0017): who sees what, and how
//! entries read. Amounts arrive as decimal strings and are never turned into numbers.

import type { Me, Schemas } from "../../api/client";
import { effectivePermissions } from "../me/access";

export type EntrySummary = Schemas["EntrySummaryDto"];
export type Entry = Schemas["EntryDto"];
export type EntryLine = Schemas["EntryLineDto"];
export type EntryStatus = Schemas["EntryStatusDto"];
export type FinanceAccount = Schemas["FinanceAccountDto"];
export type FinanceJournal = Schemas["FinanceJournalDto"];

export interface FinanceAccess {
  /** Journals, entries and the overview: finance, the director, the auditor. */
  read: boolean;
  /** Post and reverse: finance only. */
  manage: boolean;
}

export function financeAccess(me: Me): FinanceAccess {
  const p = effectivePermissions(me);
  const manage = p.has("finance.manage");
  return { read: manage || p.has("finance.read"), manage };
}

export interface FinanceSettingsAccess {
  /** The account mapping and tax codes: finance, the director, the auditor. */
  read: boolean;
  /** Draft, edit, submit and withdraw a proposal: finance. */
  manage: boolean;
  /** Approve or reject someone else's proposal: the director. */
  approve: boolean;
}

export function financeSettingsAccess(me: Me): FinanceSettingsAccess {
  const p = effectivePermissions(me);
  const manage = p.has("finance.manage");
  const approve = p.has("finance.approve");
  return { read: manage || approve || p.has("finance.read"), manage, approve };
}

export const ENTRY_STATUSES: EntryStatus[] = ["posted", "reversed"];

export function isEntryStatus(v: unknown): v is EntryStatus {
  return typeof v === "string" && (ENTRY_STATUSES as string[]).includes(v);
}

export const ENTRY_STATUS_LABEL: Record<EntryStatus, string> = {
  posted: "Posted",
  reversed: "Reversed",
};

export const ENTRY_STATUS_TONE: Record<EntryStatus, string> = {
  posted: "bg-success-50 text-success",
  reversed: "bg-line text-ink-subtle",
};

const SOURCE_LABEL: Record<string, string> = {
  opening_invoice: "Opening invoice",
  customer_invoice: "Invoice",
  sales_invoice: "Invoice",
  credit_note: "Credit note",
  customer_payment: "Payment",
  supplier_bill: "Supplier bill",
  supplier_payment: "Supplier payment",
  payment_run: "Payment run",
  write_off: "Write-off",
  manual_adjustment: "Manual adjustment",
  cash_difference: "Cash difference",
  customer_refund: "Refund",
  money_transfer: "Money moved out",
  money_transfer_arrival: "Money moved in",
  entry_reversal: "Reversal",
};

/** What posted an entry, as people say it: "Reverses JE-2026-01371", "Payment". */
export function sourceLabel(e: Pick<EntrySummary, "source" | "reverses">): string {
  if (e.reverses) return `Reverses ${e.reverses.code}`;
  return SOURCE_LABEL[e.source.kind] ?? e.source.kind.replaceAll("_", " ");
}

/** Who the entry is about: one name, "2 customers", or a dash. */
export function partnerLabel(e: Pick<EntrySummary, "partner_name" | "partner_count">): string {
  if (e.partner_name) return e.partner_name;
  if (e.partner_count > 1) return `${e.partner_count} customers or suppliers`;
  return "—";
}

/** "9500.00" → "9,500.00" (no currency, for table columns); a dash without a value. */
export function amount(v: string | null | undefined): string {
  if (v == null || v === "") return "—";
  const neg = v.startsWith("-");
  const [int, frac = "00"] = (neg ? v.slice(1) : v).split(".");
  return `${neg ? "−" : ""}${int!.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${frac.padEnd(2, "0").slice(0, 2)}`;
}

/** "2026-12" for the month a date falls in. */
export function monthOf(date: string): string {
  return date.slice(0, 7);
}

/** The last `n` calendar months up to `today`'s, newest first: ["2026-12", "2026-11", …]. */
export function recentMonths(today: string, n = 12): string[] {
  let year = Number(today.slice(0, 4));
  let month = Number(today.slice(5, 7));
  const out: string[] = [];
  for (let i = 0; i < n; i++) {
    out.push(`${year}-${String(month).padStart(2, "0")}`);
    month -= 1;
    if (month === 0) {
      month = 12;
      year -= 1;
    }
  }
  return out;
}

const MONTH = new Intl.DateTimeFormat("en-GB", {
  month: "short",
  year: "numeric",
  timeZone: "UTC",
});

/** "2026-12" → "Dec 2026". */
export function monthLabel(month: string): string {
  const d = new Date(`${month}-01T00:00:00Z`);
  return Number.isNaN(d.getTime()) ? month : MONTH.format(d);
}

export const FINANCE_ERROR: Record<string, string> = {
  ALREADY_REVERSED: "This entry is already reversed.",
  MATCHED_PAYMENTS: "Payments are matched to this entry. Unmatch them first, then reverse it.",
  USE_WRITE_OFF_REVERSE: "This entry is a write-off. Reverse it from the write-off.",
  PERIOD_CLOSED: "That month is closed. Choose a date in an open month.",
  ENTRY_RULES: "A reversal can't be reversed. Post a new entry instead.",
  FORBIDDEN: "Your roles don't allow this.",
  PROPOSAL_PENDING: "A proposal is already under way. Decide or withdraw it first.",
  SELF_APPROVAL:
    "You drafted, edited or submitted this. Someone else with finance approval must decide it.",
  VERSION_CONFLICT: "This changed since you opened it. Reload to see the latest.",
  TAX_SETTINGS_NOT_APPROVED:
    "No tax codes are approved yet. Finance proposes them and the director approves them.",
};
