//! Customer statements and receivables ageing (plan `finance` phase 5.4; designs F9, F9p, F9a,
//! F10): the rules the screens share. Money stays in `0.00` strings, worked in whole cents.

import type { Schemas } from "../../../api/client";
import { amount } from "../finance";
import { AGEING_BANDS, sign, sum, type AgeingBand } from "../payables/runs";
import { formatDate } from "../../products/stockLabels";

export type Statement = Schemas["CustomerStatementDto"];
export type StatementLine = Schemas["StatementLineDto"];
export type AccountLine = Schemas["AccountLineDto"];
export type ReceivablesRow = Schemas["ReceivablesAgeingRowDto"];

export { AGEING_BANDS, type AgeingBand };

const DATE = /^\d{4}-\d{2}-\d{2}$/;

export function isDate(v: unknown): v is string {
  return typeof v === "string" && DATE.test(v);
}

/** The default period: from the first of last month to `today`. */
export function defaultPeriod(today: string): { from: string; to: string } {
  const [y, m] = today.split("-").map(Number) as [number, number];
  const year = m === 1 ? y - 1 : y;
  const month = m === 1 ? 12 : m - 1;
  return { from: `${year}-${String(month).padStart(2, "0")}-01`, to: today };
}

/** The period asked for, or the default; `to` before `from` swaps them. */
export function period(
  search: { from?: string; to?: string },
  today: string,
): { from: string; to: string } {
  const d = defaultPeriod(today);
  const from = isDate(search.from) ? search.from : d.from;
  const to = isDate(search.to) ? search.to : d.to;
  return from <= to ? { from, to } : { from: to, to: from };
}

export const KIND_LABEL: Record<string, string> = {
  invoice: "Invoice",
  payment: "Payment",
  refund: "Refund",
  reversal: "Reversal",
  other: "Entry",
};

/** "Payment RCP-2026-00001 · M-Pesa QK7X2ABC9D", as the statement's details column reads. */
export function lineDetails(l: Pick<AccountLine, "kind" | "document" | "detail">): string {
  const kind = KIND_LABEL[l.kind] ?? "Entry";
  return l.detail ? `${kind} ${l.document} · ${l.detail}` : `${kind} ${l.document}`;
}

/** A debit or credit cell: blank when the line is on the other side. */
export function sideCell(v: string): string {
  return sign(v) === 0 ? "" : amount(v);
}

/** Everything past due on the statement's last day. */
export function overdueOf(a: Pick<Statement["ageing"], AgeingBand>): string {
  return sum([a.days_1_30, a.days_31_60, a.days_61_90, a.over_90]);
}

/** A receivables row's amount past due. */
export function rowOverdue(r: ReceivablesRow): string {
  return sum([r.days_1_30, r.days_31_60, r.days_61_90, r.over_90]);
}

export function overLimit(r: ReceivablesRow): boolean {
  return r.credit_limit != null && sign(sum([r.balance, `-${r.credit_limit}`])) > 0;
}

export interface AgeingFilter {
  overLimit?: boolean;
  overdue?: boolean;
}

export function filterRows(rows: ReceivablesRow[], f: AgeingFilter): ReceivablesRow[] {
  return rows.filter(
    (r) => (!f.overLimit || overLimit(r)) && (!f.overdue || sign(rowOverdue(r)) > 0),
  );
}

/** Days from `from` to `to` (both `YYYY-MM-DD`). */
export function daysBetween(from: string, to: string): number {
  return Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);
}

/** The band an open invoice falls in on `asOf`, by days past its due date. */
export function bandOf(item: Pick<AccountLine, "date" | "due_date">, asOf: string): AgeingBand {
  const late = daysBetween(item.due_date ?? item.date, asOf);
  if (late <= 0) return "not_due";
  if (late <= 30) return "days_1_30";
  if (late <= 60) return "days_31_60";
  if (late <= 90) return "days_61_90";
  return "over_90";
}

export function bandLabel(band: AgeingBand): string {
  return AGEING_BANDS.find(([b]) => b === band)?.[1] ?? band;
}

export function isBand(v: unknown): v is AgeingBand {
  return AGEING_BANDS.some(([b]) => b === v);
}

/** The text sent on WhatsApp with the statement (design F9 "Send to WhatsApp"). */
export function statementText(s: Statement): string {
  const a = s.ageing;
  const lines = [
    `Statement · ${s.customer.name} (${s.customer.code})`,
    `${formatDate(s.from)} – ${formatDate(s.to)}`,
    `Opening balance: KES ${amount(s.opening_balance)}`,
    `Closing balance: KES ${amount(s.closing_balance)}`,
    `Not due ${amount(a.not_due)} · Overdue ${amount(overdueOf(a))}` +
      (sign(a.unallocated) > 0 ? ` · On account −${amount(a.unallocated)}` : ""),
  ];
  if (s.open_invoices.length > 0) {
    lines.push(
      "Open invoices: " +
        s.open_invoices
          .map(
            (i) =>
              `${i.document} ${amount(i.balance_due)}${i.due_date ? ` due ${formatDate(i.due_date)}` : ""}`,
          )
          .join("; "),
    );
  }
  lines.push("Medina Pharmaceuticals");
  return lines.join("\n");
}

/** A WhatsApp link to a Kenyan number (`+254 7…` or `07…`) with the text; null without one. */
export function whatsAppTo(phone: string | null | undefined, text: string): string | null {
  if (!phone) return null;
  let digits = phone.replace(/\D/g, "");
  if (digits.startsWith("0")) digits = `254${digits.slice(1)}`;
  if (!/^254\d{9}$/.test(digits)) return null;
  return `https://wa.me/${digits}?text=${encodeURIComponent(text)}`;
}

/** A mailto link with the statement in the body; null without an address. */
export function mailTo(email: string | null | undefined, s: Statement): string | null {
  if (!email) return null;
  const subject = `Statement ${formatDate(s.from)} – ${formatDate(s.to)}`;
  return `mailto:${email}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(statementText(s))}`;
}

export const STATEMENT_ERROR: Record<string, string> = {
  NOT_FOUND: "That customer was not found.",
  BALANCE_ON_LEDGER:
    "This customer is on the ledger: the balance comes from posted entries. Record a payment or an invoice instead.",
};

/** The short text for a run's statement link (WhatsApp body, email body). */
export function runText(
  run: { period_from: string; as_of: string },
  c: { customer_name: string; customer_code: string; balance: string; overdue: string },
): string {
  return [
    `Statement · ${c.customer_name} (${c.customer_code})`,
    `${formatDate(run.period_from)} – ${formatDate(run.as_of)}`,
    `Balance: KES ${amount(c.balance)}`,
    `Overdue: KES ${amount(c.overdue)}`,
    "Medina Pharmaceuticals",
  ].join("\n");
}

/** A mailto link with a run's statement text; null without an address. */
export function runMailTo(
  email: string | null | undefined,
  run: { period_from: string; as_of: string },
  c: Parameters<typeof runText>[1],
): string | null {
  if (!email) return null;
  const subject = `Statement ${formatDate(run.period_from)} – ${formatDate(run.as_of)}`;
  return `mailto:${email}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(runText(run, c))}`;
}

export const RUN_ERROR: Record<string, string> = {
  NO_STATEMENTS_DUE: "No customer matches: nobody owes anything on that date.",
  RUN_TOO_LARGE: "Too many customers match. Choose a branch or overdue only.",
  NOT_FOUND: "That statement run was not found.",
};
