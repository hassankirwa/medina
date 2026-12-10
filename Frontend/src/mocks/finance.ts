//! Mock finance sub-ledger (plan `finance` phase 2; designs J1, J2): posted entries with lines,
//! matches and a reversal, the accounts and journals. Like the API: reading needs
//! `finance.read` or `finance.manage`, reversing needs `finance.manage`; an entry is reversed
//! once, never a reversal, and not while a payment is matched to it. Every name and amount is
//! made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { branches, personas } from "./personas";

type Entry = Schemas["EntryDto"];
type Line = Schemas["EntryLineDto"];
type Account = Schemas["FinanceAccountDto"];
type Journal = Schemas["FinanceJournalDto"];

const ORG_PREFIX = "00000000-0000-4000-8000-0000000f";
const uid = (n: number) => `${ORG_PREFIX}${n.toString(16).padStart(4, "0")}`;

export const ACCOUNTS: Account[] = [
  ["1010", "M-Pesa", "mpesa"],
  ["1020", "Bank: KCB", "bank"],
  ["1030-MSA", "Cash: Mombasa", "cash"],
  ["1100", "Receivables control", "receivable"],
  ["1150", "VAT withheld by customers", "tax"],
  ["1300", "VAT input", "tax"],
  ["2100", "Payables control", "payable"],
  ["2200", "VAT output", "tax"],
  ["3900", "Opening balances", "equity"],
  ["4000", "Sales, standard-rated", "revenue"],
  ["5000", "Purchases (goods received)", "expense"],
  ["5100", "Purchase price variance", "expense"],
  ["6100", "Bad debts", "expense"],
  ["6200", "Bank charges", "expense"],
  // Appended, so the ids above keep their places (finance gaps G4).
  ["2215", "VAT bad-debt relief", "tax"],
].map(([code, name, kind], i) => ({
  id: uid(0x100 + i),
  code: code!,
  name: name!,
  kind: kind!,
  branch_id: kind === "cash" ? branches.mombasa.id : null,
  active: true,
}));

const JOURNALS: Journal[] = [
  ["ADJ", "Adjustments", "adjustment"],
  ["BANK", "Bank: KCB", "bank"],
  ["CASH-MSA", "Cash: Mombasa", "cash"],
  ["MPESA", "M-Pesa", "mpesa"],
  ["PUR", "Purchases", "purchase"],
  ["SAL", "Sales", "sale"],
].map(([code, name, kind], i) => ({
  id: uid(0x200 + i),
  code: code!,
  name: name!,
  kind: kind!,
  branch_id: kind === "cash" ? branches.mombasa.id : null,
  active: true,
}));

/** The mock journals, for other mocks (a payment run's journal). */
export function mockJournals(): Journal[] {
  return JOURNALS;
}

const account = (code: string) => ACCOUNTS.find((a) => a.code === code)!;
const journal = (code: string) => JOURNALS.find((j) => j.code === code)!;

const FINANCE = personas.find((p) => p.id === "finance")!.me as Me;
// The customers mock's ids (CUS-00118, CUS-00131), so receipts and statements meet.
const CUSTOMERS = {
  coast: { id: "c2000000-0000-4000-8000-000000000118", name: "Coast Care Pharmacy" },
  lakeview: { id: "c2000000-0000-4000-8000-000000000131", name: "Lakeview Chemists" },
};
const SUPPLIER = { id: uid(0x401), name: "Cosmos Pharma (synthetic)" };

/** JE-2026-00001, the seeded supplier bill's entry: the bills mock shows the bill behind it. */
export const SEEDED_BILL_ENTRY = {
  id: uid(1),
  code: "JE-2026-00001",
  supplier: { ...SUPPLIER, code: "SUP-COSMOS" },
  date: "2026-12-01",
  due: "2026-12-31",
  receipt: 41,
};

let entries: Entry[] = [];
/** Entry id → the invoice number people know it by (an opening invoice's old number). */
let documents = new Map<string, string>();
let lineSeq = 0;
let matchSeq = 0;

function line(
  code: string,
  side: "debit" | "credit",
  amount: string,
  opts: {
    partner?: { id: string; name: string };
    supplier?: boolean;
    text?: string;
    due?: string;
  } = {},
): Line {
  const a = account(code);
  const open = a.kind === "receivable" || a.kind === "payable";
  lineSeq += 1;
  return {
    id: uid(0x1000 + lineSeq),
    line_no: 0,
    account_id: a.id,
    account_code: a.code,
    account_name: a.name,
    customer_id: opts.partner && !opts.supplier ? opts.partner.id : null,
    supplier_id: opts.partner && opts.supplier ? opts.partner.id : null,
    partner_name: opts.partner?.name ?? null,
    description: opts.text ?? null,
    tax_code: null,
    due_date: opts.due ?? null,
    side,
    amount,
    balance_due: open ? amount : null,
    matches: [],
  };
}

function entry(
  n: number,
  date: string,
  journalCode: string,
  branch: { id: string; name: string },
  source: string,
  lines: Line[],
): Entry {
  const j = journal(journalCode);
  const total = lines.filter((l) => l.side === "debit")[0]!.amount;
  return {
    id: uid(n),
    code: `JE-2026-${String(n).padStart(5, "0")}`,
    entry_date: date,
    journal_id: j.id,
    journal_code: j.code,
    journal_name: j.name,
    branch_id: branch.id,
    branch_name: branch.name,
    source: { kind: source, id: uid(0x500 + n) },
    description: null,
    status: "posted",
    reverses: null,
    reversed_by: null,
    posted_by: FINANCE.user_id,
    posted_by_name: FINANCE.display_name,
    approved_by: null,
    approved_by_name: null,
    posted_at: `${date}T12:10:00Z`,
    total,
    lines: lines.map((l, i) => ({ ...l, line_no: i + 1 })),
  };
}

function cents(v: string): bigint {
  const [int, frac = ""] = v.split(".");
  return BigInt(int!) * 100n + BigInt((frac + "00").slice(0, 2));
}

function money(c: bigint): string {
  return `${c / 100n}.${String(c % 100n).padStart(2, "0")}`;
}

function match(
  debit: Line,
  debitEntry: Entry,
  credit: Line,
  creditEntry: Entry,
  amount: string,
  at: string,
) {
  matchSeq += 1;
  const id = uid(0x2000 + matchSeq);
  for (const [l, other, otherEntry] of [
    [debit, credit, creditEntry],
    [credit, debit, debitEntry],
  ] as const) {
    l.matches.push({
      id,
      other_line_id: other.id,
      other_entry_id: otherEntry.id,
      other_entry_code: otherEntry.code,
      amount,
      matched_at: at,
      undone_at: null,
      undo_reason: null,
    });
    l.balance_due = money(cents(l.balance_due!) - cents(amount));
  }
  return id;
}

function unmatch(id: string, at: string, reason: string) {
  for (const e of entries)
    for (const l of e.lines)
      for (const m of l.matches)
        if (m.id === id && !m.undone_at) {
          m.undone_at = at;
          m.undo_reason = reason;
          l.balance_due = money(cents(l.balance_due!) + cents(m.amount));
        }
}

function mirror(original: Entry, n: number, date: string, reason: string): Entry {
  const reversal = entry(
    n,
    date,
    original.journal_code,
    { id: original.branch_id, name: original.branch_name },
    "entry_reversal",
    original.lines.map((l) => ({
      ...l,
      id: uid(0x1000 + ++lineSeq),
      side: l.side === "debit" ? "credit" : "debit",
      due_date: null,
      balance_due: l.balance_due == null ? null : l.amount,
      matches: [],
    })),
  );
  reversal.source.id = original.id;
  reversal.description = `Reversal of ${original.code}`;
  reversal.reverses = {
    id: original.id,
    code: original.code,
    entry_date: original.entry_date,
    reason,
  };
  original.reversed_by = { id: reversal.id, code: reversal.code, entry_date: date, reason };
  original.status = "reversed";
  entries.push(reversal);
  // The reversal settles what the original still had due.
  original.lines.forEach((l, i) => {
    const back = reversal.lines[i]!;
    if (l.balance_due && cents(l.balance_due) > 0n) {
      const [d, de, c, ce] =
        l.side === "debit" ? [l, original, back, reversal] : [back, reversal, l, original];
      match(d, de, c, ce, l.balance_due, `${date}T09:00:00Z`);
    }
  });
  return reversal;
}

export function resetFinance(): void {
  entries = [];
  documents = new Map();
  lineSeq = 0;
  matchSeq = 0;
  const main = { id: branches.main.id, name: branches.main.name };
  const msa = { id: branches.mombasa.id, name: branches.mombasa.name };
  const ksm = { id: branches.kisumu.id, name: branches.kisumu.name };
  const bill = entry(1, "2026-12-01", "PUR", main, "supplier_bill", [
    line("5000", "debit", "88200.00", { text: "Goods received GRN-00041" }),
    line("2100", "credit", "88200.00", { partner: SUPPLIER, supplier: true, due: "2026-12-31" }),
  ]);
  const cheque = entry(2, "2026-12-04", "BANK", ksm, "customer_payment", [
    line("1020", "debit", "9500.00", { text: "Cheque 004512 deposited" }),
    line("1100", "credit", "9500.00", { partner: CUSTOMERS.lakeview, text: "Payment" }),
  ]);
  const lakeviewInvoice = entry(3, "2026-11-20", "SAL", ksm, "opening_invoice", [
    line("1100", "debit", "9500.00", { partner: CUSTOMERS.lakeview, due: "2026-12-20" }),
    line("4000", "credit", "9500.00", { text: "Opening invoice INV-0160" }),
  ]);
  const coastInvoice = entry(4, "2026-12-05", "SAL", msa, "opening_invoice", [
    line("1100", "debit", "7900.60", { partner: CUSTOMERS.coast, due: "2027-01-04" }),
    line("4000", "credit", "7900.60", { text: "Opening invoice INV-0231" }),
  ]);
  const cash = entry(5, "2026-12-09", "CASH-MSA", msa, "customer_payment", [
    line("1030-MSA", "debit", "5000.00", { text: "Counter receipt" }),
    line("1100", "credit", "5000.00", { partner: CUSTOMERS.coast }),
  ]);
  entries.push(bill, cheque, lakeviewInvoice, coastInvoice, cash);
  documents.set(lakeviewInvoice.id, "INV-0160");
  documents.set(coastInvoice.id, "INV-0231");
  const chequeMatch = match(
    lakeviewInvoice.lines[0]!,
    lakeviewInvoice,
    cheque.lines[1]!,
    cheque,
    "9500.00",
    "2026-12-04T15:10:00Z",
  );
  match(
    coastInvoice.lines[0]!,
    coastInvoice,
    cash.lines[1]!,
    cash,
    "5000.00",
    "2026-12-09T10:00:00Z",
  );
  unmatch(chequeMatch, "2026-12-09T08:30:00Z", "Cheque bounced: invoice re-opened");
  mirror(cheque, 6, "2026-12-09", "Bounced cheque, returned unpaid by KCB. Customer put on hold.");
}
resetFinance();

/** A line of an entry another mock posts (a supplier bill): amounts are `0.00` strings. */
export interface PostedLine {
  account_code: string;
  side: "debit" | "credit";
  amount: string;
  tax_code?: string | null;
  supplier?: { id: string; name: string };
  customer?: { id: string; name: string };
  due?: string;
  text?: string;
}

/** Posts an entry for another mock, as the API's posting service does; returns its id and code. */
export function postMockEntry(p: {
  date: string;
  journal: string;
  branch: { id: string; name: string };
  source: string;
  sourceId: string;
  by: Me;
  lines: PostedLine[];
  description?: string;
  postedAt?: string;
}): { id: string; code: string } {
  const n = entries.length + 1;
  const e = entry(
    n,
    p.date,
    p.journal,
    p.branch,
    p.source,
    p.lines.map((l) => ({
      ...line(l.account_code, l.side, l.amount, {
        partner: l.supplier ?? l.customer,
        supplier: !!l.supplier,
        due: l.due,
        text: l.text,
      }),
      tax_code: l.tax_code ?? null,
    })),
  );
  e.source = { kind: p.source, id: p.sourceId };
  e.posted_by = p.by.user_id;
  e.posted_by_name = p.by.display_name;
  e.posted_at = p.postedAt ?? new Date().toISOString();
  e.description = p.description ?? null;
  e.total = money(
    e.lines.filter((l) => l.side === "debit").reduce((t, l) => t + cents(l.amount), 0n),
  );
  entries.push(e);
  return { id: e.id, code: e.code };
}

/** Every posted entry, live: the month-end mock totals them. */
export function mockEntries(): Entry[] {
  return entries;
}

/** One posted entry, live: other mocks read its lines' balances due and matches. */
export function mockEntry(id: string): Entry | undefined {
  return entries.find((e) => e.id === id);
}

/** Names an invoice entry for receipts and statements (an opening invoice's old number). */
export function setMockDocument(entryId: string, document: string): void {
  documents.set(entryId, document);
}

export function mockDocument(entryId: string): string {
  return documents.get(entryId) ?? entries.find((e) => e.id === entryId)?.code ?? "";
}

/** A customer's Receivables debits still owed on posted entries: their invoices. */
export function openCustomerLines(customerId: string): Array<{ entry: Entry; line: Line }> {
  return entries.flatMap((e) =>
    e.status !== "posted"
      ? []
      : e.lines
          .filter(
            (l) =>
              l.customer_id === customerId &&
              l.side === "debit" &&
              l.balance_due != null &&
              cents(l.balance_due) > 0n,
          )
          .map((line) => ({ entry: e, line })),
  );
}

/** Every line on a customer's Receivables account, reversed entries and mirrors included. */
export function customerAccountLines(customerId: string): Array<{ entry: Entry; line: Line }> {
  return entries.flatMap((e) =>
    e.lines
      .filter((l) => l.customer_id === customerId && l.account_code === "1100")
      .map((line) => ({ entry: e, line })),
  );
}

/** Customers with anything on Receivables: their balance comes from the ledger. */
export function ledgerCustomers(): string[] {
  return [
    ...new Set(
      entries.flatMap((e) =>
        e.lines
          .filter((l) => l.account_code === "1100" && l.customer_id)
          .map((l) => l.customer_id!),
      ),
    ),
  ];
}

/** When the match behind a line was made, for days to pay: the other side's entry date. */
export function lineMatches(lineId: string): Array<{ entry_date: string; amount: string }> {
  const { l } = findLine(lineId);
  return l.matches
    .filter((m) => !m.undone_at)
    .map((m) => ({
      entry_date: entries.find((e) => e.id === m.other_entry_id)?.entry_date ?? "",
      amount: m.amount,
    }));
}

function findLine(id: string): { e: Entry; l: Line } {
  for (const e of entries) for (const l of e.lines) if (l.id === id) return { e, l };
  throw new Error(`mock line ${id} not found`);
}

/** Matches an invoice's debit line with a payment's credit line, as the API's matching does. */
export function matchMockLines(debitLineId: string, creditLineId: string, amount: string): string {
  const d = findLine(debitLineId);
  const c = findLine(creditLineId);
  return match(d.l, d.e, c.l, c.e, amount, new Date().toISOString());
}

export function unmatchMock(matchId: string, reason: string): void {
  unmatch(matchId, new Date().toISOString(), reason);
}

/** Posts the mirror of an entry (nothing may be matched to it but its own leftovers). */
export function reverseMockEntry(id: string, date: string, reason: string): Entry {
  const original = entries.find((e) => e.id === id)!;
  return mirror(original, entries.length + 1, date, reason);
}

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function err(status: number, code: string, message: string, field?: string) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-finance",
      details: field ? { fields: [{ field, message }] } : {},
    },
    { status },
  );
}

const reads = (me: Me) =>
  me.organization_permissions.includes("finance.read") ||
  me.organization_permissions.includes("finance.manage");

function summary(e: Entry): Schemas["EntrySummaryDto"] {
  const names = [...new Set(e.lines.map((l) => l.partner_name).filter((n) => n != null))];
  return {
    id: e.id,
    code: e.code,
    entry_date: e.entry_date,
    journal_id: e.journal_id,
    journal_code: e.journal_code,
    journal_name: e.journal_name,
    branch_id: e.branch_id,
    branch_name: e.branch_name,
    source: e.source,
    description: e.description,
    reverses: e.reverses,
    status: e.status,
    partner_name: names.length === 1 ? names[0]! : null,
    partner_count: names.length,
    total: e.total,
  };
}

const newestFirst = (a: Entry, b: Entry) =>
  b.entry_date.localeCompare(a.entry_date) || b.code.localeCompare(a.code);

export const financeHandlers = [
  http.get("*/api/v1/finance/entries", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!reads(me)) return err(403, "FORBIDDEN", "You need finance.read.");
    const p = new URL(request.url).searchParams;
    const period = p.get("period");
    if (period && !/^\d{4}-(0[1-9]|1[0-2])$/.test(period))
      return err(422, "VALIDATION_FAILED", "must be a month, YYYY-MM", "period");
    const q = p.get("q")?.trim().toLowerCase();
    const limit = Number(p.get("limit") ?? 50);
    let list = [...entries]
      .sort(newestFirst)
      .filter(
        (e) =>
          (!p.get("journal_id") || e.journal_id === p.get("journal_id")) &&
          (!p.get("status") || e.status === p.get("status")) &&
          (!period || e.entry_date.startsWith(period)) &&
          (!p.get("branch_id") || e.branch_id === p.get("branch_id")) &&
          (!p.get("account_id") || e.lines.some((l) => l.account_id === p.get("account_id"))) &&
          (!q ||
            e.code.toLowerCase().includes(q) ||
            e.lines.some((l) => l.partner_name?.toLowerCase().includes(q))),
      );
    const after = p.get("after");
    if (after) list = list.slice(list.findIndex((e) => e.id === after) + 1);
    const page = list.slice(0, limit);
    return HttpResponse.json({
      items: page.map(summary),
      next_cursor: list.length > limit ? page[page.length - 1]!.id : null,
    });
  }),
  http.get("*/api/v1/finance/entries/:id", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!reads(me)) return err(403, "FORBIDDEN", "You need finance.read.");
    const e = entries.find((x) => x.id === params.id);
    return e ? HttpResponse.json(e) : err(404, "NOT_FOUND", "journal entry not found");
  }),
  http.post("*/api/v1/finance/entries/:id/reverse", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!me.organization_permissions.includes("finance.manage"))
      return err(403, "FORBIDDEN", "You need finance.manage.");
    const body = (await request.json()) as Schemas["ReverseEntryRequest"];
    if (!/^\d{4}-\d{2}-\d{2}$/.test(body.entry_date ?? ""))
      return err(422, "VALIDATION_FAILED", "must be a date, YYYY-MM-DD", "entry_date");
    if (!body.reason?.trim())
      return err(422, "VALIDATION_FAILED", "is required, at most 500 characters", "reason");
    const original = entries.find((x) => x.id === params.id);
    if (!original) return err(404, "NOT_FOUND", "journal entry not found");
    if (original.reversed_by) return err(409, "ALREADY_REVERSED", "this entry is already reversed");
    if (original.reverses) return err(409, "ENTRY_RULES", "a reversal is not reversed");
    if (original.source.kind === "write_off")
      return err(
        409,
        "USE_WRITE_OFF_REVERSE",
        "this entry is a write-off: reverse it from the write-off",
      );
    if (original.lines.some((l) => l.matches.some((m) => !m.undone_at)))
      return err(
        409,
        "MATCHED_PAYMENTS",
        "this entry has payments matched to it: unmatch them before reversing",
      );
    const reversal = mirror(original, entries.length + 1, body.entry_date, body.reason.trim());
    return HttpResponse.json(reversal, { status: 201 });
  }),
  http.get("*/api/v1/finance/accounts", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    return reads(me)
      ? HttpResponse.json(ACCOUNTS)
      : err(403, "FORBIDDEN", "You need finance.read.");
  }),
  http.get("*/api/v1/finance/journals", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    return reads(me)
      ? HttpResponse.json(JOURNALS)
      : err(403, "FORBIDDEN", "You need finance.read.");
  }),
];
