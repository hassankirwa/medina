//! Statements and receivables ageing in mock mode (plan `finance` phase 5.4; designs F9, F9a,
//! F10): worked out on every read from the finance ledger mock's Receivables lines, as the API
//! does from posted entries. A customer with ledger history takes its credit balance from here
//! (the customers mock asks), and recorded balances no longer apply to it.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { customerAccountLines, ledgerCustomers, lineMatches, mockDocument } from "./finance";
import { customerPayments, paymentOfEntry } from "./financePayments";
import { mockCreditLimit, mockCustomer, setLedgerBalance } from "./customers";
import { personas } from "./personas";

type AccountLine = Schemas["AccountLineDto"];
type Band = "not_due" | "days_1_30" | "days_31_60" | "days_61_90" | "over_90";

const BANDS: Band[] = ["not_due", "days_1_30", "days_31_60", "days_61_90", "over_90"];
const METHOD: Record<string, string> = {
  mpesa: "M-Pesa",
  bank_transfer: "Bank transfer",
  cheque: "Cheque",
  cash: "Cash",
};

function cents(v: string | null | undefined): bigint {
  const t = (v ?? "0").trim();
  const neg = t.startsWith("-");
  const [i, f = ""] = (neg ? t.slice(1) : t).split(".");
  const c = BigInt(i || "0") * 100n + BigInt((f + "00").slice(0, 2));
  return neg ? -c : c;
}

function money(c: bigint): string {
  const neg = c < 0n;
  const a = neg ? -c : c;
  return `${neg ? "-" : ""}${a / 100n}.${String(a % 100n).padStart(2, "0")}`;
}

/** Today in Nairobi (UTC+3 all year). */
function today(): string {
  return new Date(Date.now() + 3 * 3_600_000).toISOString().slice(0, 10);
}

function days(from: string, to: string): number {
  return Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);
}

function band(due: string, asOf: string): Band {
  const late = days(due, asOf);
  if (late <= 0) return "not_due";
  if (late <= 30) return "days_1_30";
  if (late <= 60) return "days_31_60";
  if (late <= 90) return "days_61_90";
  return "over_90";
}

function lines(customerId: string): AccountLine[] {
  return customerAccountLines(customerId)
    .map(({ entry: e, line: l }): AccountLine => {
      const payment = paymentOfEntry(e.id);
      let kind = "other";
      let document = e.code;
      let detail: string | null = e.description ?? l.description ?? null;
      if (e.reverses) {
        kind = "reversal";
        detail = e.reverses.reason ?? detail;
      } else if (e.source.kind === "opening_invoice") {
        kind = "invoice";
        document = mockDocument(e.id);
        detail = "Opening invoice";
      } else if (payment) {
        kind = "payment";
        document = payment.code;
        const label = METHOD[payment.method] ?? payment.method;
        detail = payment.reference ? `${label} ${payment.reference}` : label;
      } else if (e.source.kind === "customer_payment") {
        kind = "payment";
      }
      return {
        line_id: l.id,
        entry_id: e.id,
        entry_code: e.code,
        date: e.entry_date,
        due_date: l.due_date ?? null,
        kind,
        document,
        detail,
        debit: l.side === "debit" ? l.amount : "0.00",
        credit: l.side === "credit" ? l.amount : "0.00",
        balance_due: l.balance_due ?? "0.00",
      };
    })
    .sort((a, b) => a.date.localeCompare(b.date) || a.entry_code.localeCompare(b.entry_code));
}

const net = (l: AccountLine) => cents(l.debit) - cents(l.credit);

interface Ageing {
  bands: Record<Band, bigint>;
  unallocated: bigint;
  balance: bigint;
}

function ageOpen(open: AccountLine[], asOf: string): Ageing {
  const bands = { not_due: 0n, days_1_30: 0n, days_31_60: 0n, days_61_90: 0n, over_90: 0n };
  let unallocated = 0n;
  for (const l of open) {
    if (cents(l.credit) > 0n) unallocated += cents(l.balance_due);
    else bands[band(l.due_date ?? l.date, asOf)] += cents(l.balance_due);
  }
  const owed = BANDS.reduce((t, b) => t + bands[b], 0n);
  return { bands, unallocated, balance: owed - unallocated };
}

const openOf = (all: AccountLine[]) =>
  all
    .filter((l) => cents(l.balance_due) > 0n)
    .sort((a, b) => (a.due_date ?? a.date).localeCompare(b.due_date ?? b.date));

// The customers mock asks here for any customer with ledger history.
setLedgerBalance((customerId) => {
  const all = lines(customerId);
  if (all.length === 0) return null;
  const asOf = today();
  const a = ageOpen(openOf(all), asOf);
  const overdue = a.bands.days_1_30 + a.bands.days_31_60 + a.bands.days_61_90 + a.bands.over_90;
  return {
    as_of: asOf,
    balance: money(all.reduce((t, l) => t + net(l), 0n)),
    overdue: money(overdue),
    ageing: {
      not_due: money(a.bands.not_due),
      days_1_30: money(a.bands.days_1_30),
      days_31_60: money(a.bands.days_31_60),
      days_61_90: money(a.bands.days_61_90),
      days_90_plus: money(a.bands.over_90),
    },
  };
});

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const reads = (me: Me) =>
  me.organization_permissions.includes("finance.read") ||
  me.organization_permissions.includes("finance.manage");

function err(status: number, code: string, message: string, field?: string) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-statements",
      details: field ? { fields: [{ field, message }] } : {},
    },
    { status },
  );
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;

function firstOfLastMonth(day: string): string {
  const [y, m] = day.split("-").map(Number) as [number, number];
  return m === 1 ? `${y - 1}-12-01` : `${y}-${String(m - 1).padStart(2, "0")}-01`;
}

export const financeStatementHandlers = [
  http.get("*/api/v1/finance/receivables/customers/:id/statement", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!reads(me)) return err(403, "FORBIDDEN", "Your roles don't allow this.");
    const c = mockCustomer(params.id as string);
    if (!c) return err(404, "NOT_FOUND", "customer not found");
    const q = new URL(request.url).searchParams;
    const to = q.get("to") || today();
    const from = q.get("from") || firstOfLastMonth(to);
    if (!DATE.test(to)) return err(422, "VALIDATION_FAILED", "must be a date", "to");
    if (!DATE.test(from)) return err(422, "VALIDATION_FAILED", "must be a date", "from");
    if (to < from) return err(422, "VALIDATION_FAILED", "is before from", "to");
    if (days(from, to) >= 366)
      return err(422, "VALIDATION_FAILED", "a statement covers at most a year", "from");
    const all = lines(c.id);
    const opening = all.filter((l) => l.date < from).reduce((t, l) => t + net(l), 0n);
    let running = opening;
    const period = all
      .filter((l) => l.date >= from && l.date <= to)
      .map((l) => {
        running += net(l);
        return { ...l, balance: money(running) };
      });
    const open = openOf(all);
    const a = ageOpen(open, to);
    const contact =
      c.contacts.find((k) => k.purpose === "accounts" && k.is_primary) ??
      c.contacts.find((k) => k.purpose === "accounts") ??
      c.contacts.find((k) => k.is_primary) ??
      c.contacts[0];
    const body: Schemas["CustomerStatementDto"] = {
      customer: {
        id: c.id,
        code: c.code,
        name: c.name,
        contact_name: contact?.name ?? null,
        phone: contact?.phone ?? null,
        email: contact?.email ?? null,
      },
      from,
      to,
      opening_balance: money(opening),
      lines: period,
      closing_balance: money(running),
      ageing: {
        not_due: money(a.bands.not_due),
        days_1_30: money(a.bands.days_1_30),
        days_31_60: money(a.bands.days_31_60),
        days_61_90: money(a.bands.days_61_90),
        over_90: money(a.bands.over_90),
        unallocated: money(a.unallocated),
        total_due: money(a.balance),
      },
      open_invoices: open.filter((l) => cents(l.credit) === 0n),
      unmatched: open.filter((l) => cents(l.credit) > 0n),
    };
    return HttpResponse.json(body);
  }),

  http.get("*/api/v1/finance/receivables/ageing", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!reads(me)) return err(403, "FORBIDDEN", "Your roles don't allow this.");
    const q = new URL(request.url).searchParams;
    const asOf = q.get("as_of") || today();
    const branch = q.get("branch_id");
    const rows: Schemas["ReceivablesAgeingRowDto"][] = [];
    for (const id of ledgerCustomers()) {
      const c = mockCustomer(id);
      if (!c || (branch && c.home_branch_id !== branch)) continue;
      const all = lines(id);
      const open = openOf(all);
      if (open.length === 0) continue;
      const a = ageOpen(open, asOf);
      // Days from invoice to the payment matched to it, weighted by the amount.
      let weighted = 0n;
      let matched = 0n;
      for (const l of all.filter((x) => cents(x.debit) > 0n && x.kind === "invoice")) {
        for (const m of lineMatches(l.line_id)) {
          weighted += cents(m.amount) * BigInt(days(l.date, m.entry_date));
          matched += cents(m.amount);
        }
      }
      const last = customerPayments(id)[0];
      rows.push({
        customer_id: c.id,
        customer_code: c.code,
        customer_name: c.name,
        home_branch_id: c.home_branch_id ?? null,
        home_branch_name: c.home_branch_name ?? null,
        status: c.status,
        credit_limit: mockCreditLimit(c.id),
        not_due: money(a.bands.not_due),
        days_1_30: money(a.bands.days_1_30),
        days_31_60: money(a.bands.days_31_60),
        days_61_90: money(a.bands.days_61_90),
        over_90: money(a.bands.over_90),
        unallocated: money(a.unallocated),
        balance: money(a.balance),
        average_days_to_pay: matched > 0n ? Number(weighted / matched) : null,
        last_payment_date: last?.date ?? null,
        last_payment_amount: last?.amount ?? null,
      });
    }
    rows.sort((x, y) => x.customer_name.localeCompare(y.customer_name));
    return HttpResponse.json({ as_of: asOf, rows } satisfies Schemas["ReceivablesAgeingDto"]);
  }),
];
