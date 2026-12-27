//! Mock customer payments (plan `finance` phase 5.2/5.3; designs F5, F5s, F5c, F6). Like the
//! API: finance (`finance.manage`) records, re-allocates and reverses; the counter
//! (`finance.counter` at a branch) records today's payment at its own branch, oldest invoice
//! first, without a withholding certificate; reading needs `finance.read` or the counter's
//! branch. A payment posts one entry (money account debit, VAT withheld debit for a
//! certificate, Receivables credit for the customer) and its allocation becomes matches on the
//! ledger mock; what is left stays on account. A reference already recorded is refused with
//! DUPLICATE_REFERENCE until confirmed. Seeded over the ledger mock: the Lakeview cheque
//! (reversed, it bounced) and the Mombasa counter cash, plus Coast Care's and Uhuru Clinic's
//! opening invoices, an M-Pesa payment and a bank payment on account. Money is whole cents in
//! bigint. Every name, code and amount is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import {
  matchMockLines,
  mockDocument,
  mockEntry,
  mockJournals,
  openCustomerLines,
  postMockEntry,
  reverseMockEntry,
  setMockDocument,
  unmatchMock,
} from "./finance";
import { mockCustomer } from "./customers";
import { branches, personas } from "./personas";

type Payment = Schemas["CustomerPaymentDto"];
type Method = Schemas["CustomerPaymentMethodDto"];
type Create = Schemas["CustomerPaymentCreate"];
type FieldErr = { field: string; message: string };

interface Rec {
  id: string;
  code: string;
  customer_id: string;
  branch_id: string;
  journal_id: string;
  method: Method;
  date: string;
  amount: string;
  reference: string | null;
  paid_by: string | null;
  cheque_bank: string | null;
  cheque_date: string | null;
  withholding: Schemas["WithholdingCertificateDto"] | null;
  note: string | null;
  at_counter: boolean;
  entry_id: string;
  entry_code: string;
  /** The Receivables credit line: its balance due is what is on account. */
  credit_line_id: string;
  recorded_by: Me;
  recorded_at: string;
  reversal: {
    by: string;
    at: string;
    reason: string;
    kind: "bounced" | "entered_in_error";
    entry_id: string;
    entry_code: string;
  } | null;
  version: number;
}

interface State {
  payments: Rec[];
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
  number: number;
}

let state: State;

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
/** The money account each receiving journal debits. */
const MONEY_ACCOUNT: Record<string, string> = {
  MPESA: "1010",
  BANK: "1020",
  "CASH-MSA": "1030-MSA",
};
const METHODS: Method[] = ["mpesa", "bank_transfer", "cash", "cheque"];

// ---- money: whole cents ----

const cents = (v: string) => {
  const neg = v.startsWith("-");
  const [i = "0", f = ""] = (neg ? v.slice(1) : v).split(".");
  const c = BigInt(i || "0") * 100n + BigInt((f + "00").slice(0, 2));
  return neg ? -c : c;
};
const text = (c: bigint) => {
  const n = c < 0n;
  const a = n ? -c : c;
  return `${n ? "-" : ""}${a / 100n}.${String(a % 100n).padStart(2, "0")}`;
};
const MONEY = /^\d{1,12}(\.\d{1,2})?$/;
const DATE = /^\d{4}-\d{2}-\d{2}$/;
const today = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};
const squash = (r: string) => r.replace(/\s+/g, "").toUpperCase();

function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-0000000d${state.seq.toString(16).padStart(4, "0")}`;
}

function branchName(id: string): string {
  return Object.values(branches).find((b) => b.id === id)?.name ?? "Branch";
}

/** The journal a method posts to: M-Pesa, the bank, or the branch's cash till. */
function journalFor(method: Method, branchId: string) {
  const js = mockJournals();
  if (method === "mpesa") return js.find((j) => j.code === "MPESA");
  if (method === "cash") return js.find((j) => j.kind === "cash" && j.branch_id === branchId);
  return js.find((j) => j.code === "BANK");
}

// ---- reading a payment off the ledger ----

function creditLine(r: Rec) {
  return mockEntry(r.entry_id)?.lines.find((l) => l.id === r.credit_line_id);
}

function total(r: Rec): bigint {
  return cents(r.amount) + (r.withholding ? cents(r.withholding.amount) : 0n);
}

function activeMatches(r: Rec) {
  return (creditLine(r)?.matches ?? []).filter(
    (m) => !m.undone_at && mockEntry(m.other_entry_id)?.source.kind !== "entry_reversal",
  );
}

function dto(r: Rec, withMatches: boolean): Payment {
  const c = mockCustomer(r.customer_id)!;
  const j = mockJournals().find((x) => x.id === r.journal_id)!;
  const onAccount = r.reversal ? 0n : cents(creditLine(r)?.balance_due ?? "0.00");
  const allocated = r.reversal ? 0n : total(r) - onAccount;
  const status: Payment["status"] = r.reversal
    ? "reversed"
    : allocated === 0n
      ? "on_account"
      : onAccount === 0n
        ? "allocated"
        : "part_allocated";
  return {
    id: r.id,
    code: r.code,
    customer_id: c.id,
    customer_code: c.code,
    customer_name: c.name,
    branch_id: r.branch_id,
    branch_name: branchName(r.branch_id),
    journal_id: j.id,
    journal_name: j.name,
    method: r.method,
    date: r.date,
    amount: r.amount,
    reference: r.reference,
    paid_by: r.paid_by,
    cheque_bank: r.cheque_bank,
    cheque_date: r.cheque_date,
    withholding: r.withholding,
    note: r.note,
    at_counter: r.at_counter,
    allocated: text(allocated),
    on_account: text(onAccount),
    refunded: "0.00",
    status,
    entry_id: r.entry_id,
    entry_code: r.entry_code,
    recorded_by_id: r.recorded_by.user_id,
    recorded_by_name: r.recorded_by.display_name,
    recorded_at: r.recorded_at,
    reversed_by_name: r.reversal?.by ?? null,
    reversed_at: r.reversal?.at ?? null,
    reverse_reason: r.reversal?.reason ?? null,
    reversal_kind: r.reversal?.kind ?? null,
    reversal_entry_id: r.reversal?.entry_id ?? null,
    reversal_entry_code: r.reversal?.entry_code ?? null,
    matches: withMatches
      ? activeMatches(r).map((m) => ({
          id: m.id,
          invoice_line_id: m.other_line_id,
          document: mockDocument(m.other_entry_id),
          invoice_date: mockEntry(m.other_entry_id)?.entry_date ?? r.date,
          amount: m.amount,
        }))
      : [],
    version: r.version,
  };
}

/** The customer's open invoices, oldest due first (then date). */
function openInvoices(customerId: string): Schemas["CustomerOpenInvoiceDto"][] {
  return openCustomerLines(customerId)
    .map(({ entry, line }) => ({
      line_id: line.id,
      entry_id: entry.id,
      document: mockDocument(entry.id),
      date: entry.entry_date,
      due_date: line.due_date,
      amount: line.amount,
      balance_due: line.balance_due!,
    }))
    .sort(
      (a, b) =>
        (a.due_date ?? a.date).localeCompare(b.due_date ?? b.date) || a.date.localeCompare(b.date),
    );
}

function onAccountOf(customerId: string): bigint {
  return state.payments
    .filter((p) => p.customer_id === customerId && !p.reversal)
    .reduce((t, p) => t + cents(creditLine(p)?.balance_due ?? "0.00"), 0n);
}

/** Oldest first: each invoice takes what it owes until the money runs out. */
function oldestFirst(
  amount: bigint,
  invoices: Array<{ line_id: string; balance_due: string }>,
): Array<{ line_id: string; amount: bigint }> {
  let left = amount;
  const out: Array<{ line_id: string; amount: bigint }> = [];
  for (const i of invoices) {
    if (left <= 0n) break;
    const take = cents(i.balance_due) < left ? cents(i.balance_due) : left;
    if (take > 0n) out.push({ line_id: i.line_id, amount: take });
    left -= take;
  }
  return out;
}

// ---- recording ----

function record(p: {
  customerId: string;
  branchId: string;
  journalId: string;
  method: Method;
  date: string;
  amount: string;
  reference: string | null;
  paidBy: string | null;
  chequeBank: string | null;
  chequeDate: string | null;
  withholding: Rec["withholding"];
  note: string | null;
  atCounter: boolean;
  by: Me;
  at: string;
  allocations: Array<{ line_id: string; amount: bigint }> | null;
}): Rec {
  const c = mockCustomer(p.customerId)!;
  const j = mockJournals().find((x) => x.id === p.journalId)!;
  const id = nextId();
  const sum = cents(p.amount) + (p.withholding ? cents(p.withholding.amount) : 0n);
  const label = `Payment from ${c.name}`;
  const posted = postMockEntry({
    date: p.date,
    journal: j.code,
    branch: { id: p.branchId, name: branchName(p.branchId) },
    source: "customer_payment",
    sourceId: id,
    by: p.by,
    postedAt: p.at,
    description: label,
    lines: [
      {
        account_code: MONEY_ACCOUNT[j.code]!,
        side: "debit",
        amount: p.amount,
        text: p.reference ? `${label}, ${p.reference}` : label,
      },
      ...(p.withholding
        ? [
            {
              account_code: "1150",
              side: "debit" as const,
              amount: p.withholding.amount,
              text: `Withholding certificate ${p.withholding.number} from ${c.name}`,
            },
          ]
        : []),
      {
        account_code: "1100",
        side: "credit",
        amount: text(sum),
        customer: { id: c.id, name: c.name },
        text: label,
      },
    ],
  });
  const entry = mockEntry(posted.id)!;
  const credit = entry.lines[entry.lines.length - 1]!;
  state.number += 1;
  const rec: Rec = {
    id,
    code: `RCP-${p.date.slice(0, 4)}-${String(state.number).padStart(5, "0")}`,
    customer_id: c.id,
    branch_id: p.branchId,
    journal_id: j.id,
    method: p.method,
    date: p.date,
    amount: p.amount,
    reference: p.reference,
    paid_by: p.paidBy,
    cheque_bank: p.chequeBank,
    cheque_date: p.chequeDate,
    withholding: p.withholding,
    note: p.note,
    at_counter: p.atCounter,
    entry_id: posted.id,
    entry_code: posted.code,
    credit_line_id: credit.id,
    recorded_by: p.by,
    recorded_at: p.at,
    reversal: null,
    version: 1,
  };
  const allocations = p.allocations ?? oldestFirst(sum, openInvoices(c.id));
  for (const a of allocations) matchMockLines(a.line_id, credit.id, text(a.amount));
  state.payments.push(rec);
  return rec;
}

/** Posts an invoice brought in from the old system, as applying an opening file does. */
export function postOpeningInvoice(p: {
  customerCode: string;
  number: string;
  date: string;
  due: string;
  amount: string;
  branchId?: string;
  by?: Me;
  at?: string;
}): void {
  const c = mockCustomer(p.customerCode)!;
  const branchId = p.branchId ?? c.home_branch_id ?? branches.main.id;
  const e = postMockEntry({
    date: p.date,
    journal: "ADJ",
    branch: { id: branchId, name: branchName(branchId) },
    source: "opening_invoice",
    sourceId: `opening-${p.number}`,
    by: p.by ?? meOf("finance"),
    postedAt: p.at ?? "2026-12-01T09:00:00Z",
    description: `Opening invoice ${p.number}`,
    lines: [
      {
        account_code: "1100",
        side: "debit",
        amount: p.amount,
        customer: { id: c.id, name: c.name },
        due: p.due,
        text: `Invoice ${p.number} from the old system`,
      },
      { account_code: "3900", side: "credit", amount: p.amount, text: "Opening balances" },
    ],
  });
  setMockDocument(e.id, p.number);
}

/** Last of the finance resets: the seeded ledger entries keep their numbers. */
/** The payment an entry posted, for statements: its receipt code, method and reference. */
export function paymentOfEntry(
  entryId: string,
): { code: string; method: Method; reference: string | null; date: string; amount: string } | null {
  const r = state.payments.find((p) => p.entry_id === entryId);
  return r
    ? { code: r.code, method: r.method, reference: r.reference, date: r.date, amount: r.amount }
    : null;
}

/** A customer's payments not reversed, newest first (the ageing's last payment). */
export function customerPayments(
  customerId: string,
): Array<{ date: string; amount: string; code: string }> {
  return state.payments
    .filter((p) => p.customer_id === customerId && !p.reversal)
    .sort((a, b) => b.date.localeCompare(a.date) || b.code.localeCompare(a.code))
    .map((p) => ({ date: p.date, amount: p.amount, code: p.code }));
}

export function resetFinancePayments(): void {
  state = { payments: [], keys: new Map(), seq: 0, number: 0 };
  const finance = meOf("finance");
  const head = meOf("head");
  postOpeningInvoice({
    customerCode: "CUS-00118",
    number: "INV-0168",
    date: "2026-09-27",
    due: "2026-10-27",
    amount: "12400.00",
  });
  postOpeningInvoice({
    customerCode: "CUS-00118",
    number: "INV-0197",
    date: "2026-11-21",
    due: "2026-12-21",
    amount: "11400.00",
  });
  postOpeningInvoice({
    customerCode: "CUS-00118",
    number: "INV-0205",
    date: "2026-11-25",
    due: "2026-12-25",
    amount: "26000.00",
  });
  postOpeningInvoice({
    customerCode: "CUS-00087",
    number: "INV-0236",
    date: "2026-12-01",
    due: "2026-12-31",
    amount: "11600.00",
  });
  const coast = mockCustomer("CUS-00118")!;
  const uhuru = mockCustomer("CUS-00087")!;
  const lakeview = mockCustomer("CUS-00131")!;
  const inv0168 = openInvoices(coast.id).find((i) => i.document === "INV-0168")!;
  const journal = (code: string) => mockJournals().find((j) => j.code === code)!.id;
  record({
    customerId: coast.id,
    branchId: branches.main.id,
    journalId: journal("MPESA"),
    method: "mpesa",
    date: "2026-12-02",
    amount: "12400.00",
    reference: "QK7X2ABC9D",
    paidBy: "Amina Hassan",
    chequeBank: null,
    chequeDate: null,
    withholding: null,
    note: null,
    atCounter: false,
    by: finance,
    at: "2026-12-02T10:20:00Z",
    allocations: [{ line_id: inv0168.line_id, amount: cents("12400.00") }],
  });
  record({
    customerId: uhuru.id,
    branchId: branches.main.id,
    journalId: journal("BANK"),
    method: "bank_transfer",
    date: "2026-12-03",
    amount: "3500.00",
    reference: "FT26337XXXXX",
    paidBy: null,
    chequeBank: null,
    chequeDate: null,
    withholding: null,
    note: "Paid before the invoice reached them.",
    atCounter: false,
    by: finance,
    at: "2026-12-03T11:05:00Z",
    allocations: [],
  });
  // The ledger mock's own payments: the bounced Lakeview cheque and the Mombasa counter cash.
  state.number += 1;
  const cheque = mockEntry("00000000-0000-4000-8000-0000000f0002")!;
  const reversal = mockEntry(cheque.reversed_by!.id)!;
  state.payments.push({
    id: nextId(),
    code: `RCP-2026-${String(state.number).padStart(5, "0")}`,
    customer_id: lakeview.id,
    branch_id: branches.kisumu.id,
    journal_id: cheque.journal_id,
    method: "cheque",
    date: cheque.entry_date,
    amount: "9500.00",
    reference: "004512",
    paid_by: null,
    cheque_bank: "KCB",
    cheque_date: "2026-12-03",
    withholding: null,
    note: null,
    at_counter: false,
    entry_id: cheque.id,
    entry_code: cheque.code,
    credit_line_id: cheque.lines[1]!.id,
    recorded_by: finance,
    recorded_at: "2026-12-04T15:00:00Z",
    reversal: {
      by: finance.display_name,
      at: "2026-12-09T08:30:00Z",
      reason: cheque.reversed_by!.reason ?? "Bounced cheque",
      kind: "bounced",
      entry_id: reversal.id,
      entry_code: reversal.code,
    },
    version: 2,
  });
  state.number += 1;
  const cash = mockEntry("00000000-0000-4000-8000-0000000f0005")!;
  state.payments.push({
    id: nextId(),
    code: `RCP-2026-${String(state.number).padStart(5, "0")}`,
    customer_id: coast.id,
    branch_id: branches.mombasa.id,
    journal_id: cash.journal_id,
    method: "cash",
    date: cash.entry_date,
    amount: "5000.00",
    reference: null,
    paid_by: "Juma Bakari",
    cheque_bank: null,
    cheque_date: null,
    withholding: null,
    note: null,
    at_counter: true,
    entry_id: cash.id,
    entry_code: cash.code,
    credit_line_id: cash.lines[1]!.id,
    recorded_by: head,
    recorded_at: "2026-12-09T10:14:00Z",
    reversal: null,
    version: 1,
  });
}
// Seeded on load like the other finance mocks; handlers.ts imports the bills mock first, so
// the bills seed keeps JE-2026-00007.
resetFinancePayments();

// ---- for the statement matching mock ----

/** A payment recorded from an M-Pesa or bank line: the line's journal, date and reference. */
export function statementPayment(p: {
  customerId: string;
  journalId: string;
  method: Method;
  date: string;
  amount: string;
  reference: string;
  paidBy: string | null;
  by: Me;
  allocations: Array<{ line_id: string; amount: string }> | null;
}): { id: string; code: string } {
  const c = mockCustomer(p.customerId)!;
  const r = record({
    customerId: c.id,
    branchId: c.home_branch_id ?? branches.main.id,
    journalId: p.journalId,
    method: p.method,
    date: p.date,
    amount: p.amount,
    reference: p.reference,
    paidBy: p.paidBy,
    chequeBank: null,
    chequeDate: null,
    withholding: null,
    note: null,
    atCounter: false,
    by: p.by,
    at: new Date().toISOString(),
    allocations:
      p.allocations?.map((a) => ({ line_id: a.line_id, amount: cents(a.amount) })) ?? null,
  });
  return { id: r.id, code: r.code };
}

/** A recorded payment as the matching mock needs it. */
export function mockPaymentBrief(id: string) {
  const r = state.payments.find((p) => p.id === id);
  if (!r) return null;
  const c = mockCustomer(r.customer_id)!;
  return {
    id: r.id,
    code: r.code,
    customer_id: r.customer_id,
    customer_code: c.code,
    customer_name: c.name,
    method: r.method,
    date: r.date,
    amount: r.amount,
    reference: r.reference,
    cheque_bank: r.cheque_bank,
    reversed_at: r.reversal?.at ?? null,
    reversal_kind: r.reversal?.kind ?? null,
    version: r.version,
  };
}

export function mockPaymentIds(): string[] {
  return state.payments.map((p) => p.id);
}

/** Reverses a cheque payment its bank returned, as the bounce does. */
export function bounceMockPayment(id: string, date: string, reason: string, by: Me): void {
  const r = state.payments.find((p) => p.id === id)!;
  if (r.reversal) return;
  for (const m of activeMatches(r)) unmatchMock(m.id, `Payment ${r.code} reversed: ${reason}`);
  const mirror = reverseMockEntry(r.entry_id, date < r.date ? r.date : date, reason);
  r.reversal = {
    by: by.display_name,
    at: new Date().toISOString(),
    reason,
    kind: "bounced",
    entry_id: mirror.id,
    entry_code: mirror.code,
  };
  r.version += 1;
}

/** The cheque register's steps change the payment's version, as the API's do. */
export function bumpMockPayment(id: string): number {
  const r = state.payments.find((p) => p.id === id)!;
  r.version += 1;
  return r.version;
}

// ---- requests ----

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function err(status: number, code: string, message: string, fields?: FieldErr[]) {
  return {
    status,
    body: {
      code,
      message,
      request_id: "mock-payments",
      details: fields ? { fields } : {},
    },
  };
}
const json = (r: { status: number; body: unknown }) =>
  HttpResponse.json(r.body as object, { status: r.status });
const invalid = (fields: FieldErr[]) =>
  err(422, "VALIDATION_FAILED", "Some fields need attention.", fields);

const has = (me: Me, p: string) => me.organization_permissions.includes(p);
const manages = (me: Me) => has(me, "finance.manage");
const readsAll = (me: Me) => manages(me) || has(me, "finance.read");
/** Branches where the person takes payments at the counter. */
const counterBranches = (me: Me) =>
  me.all_branches && has(me, "finance.counter")
    ? Object.values(branches).map((b) => b.id)
    : me.branches.filter((b) => b.permissions.includes("finance.counter")).map((b) => b.branch.id);

async function withKey(
  request: Request,
  run: () => Promise<{ status: number; body: unknown }> | { status: number; body: unknown },
) {
  const key = request.headers.get("Idempotency-Key");
  if (!key) return json(err(400, "IDEMPOTENCY_KEY_REQUIRED", "Idempotency-Key is required"));
  const seen = state.keys.get(key);
  if (seen) return json(seen);
  const r = await run();
  if (r.status < 500) state.keys.set(key, r);
  return json(r);
}

function checkCreate(b: Create, me: Me): { status: number; body: unknown } | Rec {
  const errors: FieldErr[] = [];
  const fe = (field: string, message: string) => errors.push({ field, message });
  const counter = !!b.at_counter;
  if (counter ? counterBranches(me).length === 0 : !manages(me))
    return err(
      403,
      "FORBIDDEN",
      counter ? "You need finance.counter." : "You need finance.manage.",
    );
  const method = b.method?.trim() as Method | undefined;
  if (!method) fe("method", "is required");
  else if (!METHODS.includes(method)) fe("method", "is mpesa, bank_transfer, cash or cheque");
  if (!b.customer_id) fe("customer_id", "is required");
  const amount = b.amount?.trim() ?? "";
  if (!amount) fe("amount", "is required");
  else if (!MONEY.test(amount) || cents(amount) <= 0n)
    fe("amount", "must be more than 0, with at most 2 decimals");
  let date = today();
  if (counter) {
    if (b.date?.trim()) fe("date", "is today at the counter");
  } else if (b.date?.trim()) {
    if (!DATE.test(b.date.trim())) fe("date", "must be a date, YYYY-MM-DD");
    else if (b.date.trim() > today()) fe("date", "is after today");
    else date = b.date.trim();
  }
  const reference = b.reference?.trim() || null;
  if (method && method !== "cash" && !reference)
    fe(
      "reference",
      method === "mpesa"
        ? "the M-Pesa code is required"
        : method === "cheque"
          ? "the cheque number is required"
          : "the bank's reference is required",
    );
  if (method === "cash" && reference) fe("reference", "cash has no reference");
  const chequeBank = b.cheque_bank?.trim() || null;
  const chequeDate = b.cheque_date?.trim() || null;
  if (method === "cheque" && !chequeBank) fe("cheque_bank", "is required");
  if (chequeDate && !DATE.test(chequeDate)) fe("cheque_date", "must be a date, YYYY-MM-DD");
  if (method !== "cheque" && (chequeBank || chequeDate)) fe("cheque_bank", "is for cheques only");
  const wNumber = b.withholding_number?.trim() || null;
  const wDate = b.withholding_date?.trim() || null;
  const wAmount = b.withholding_amount?.trim() || null;
  let withholding: Rec["withholding"] = null;
  if (wNumber || wDate || wAmount) {
    if (counter) fe("withholding_number", "withholding certificates are recorded by finance");
    else {
      if (!wNumber) fe("withholding_number", "is required");
      if (!wDate) fe("withholding_date", "is required");
      else if (!DATE.test(wDate)) fe("withholding_date", "must be a date, YYYY-MM-DD");
      else if (wDate > today()) fe("withholding_date", "is after today");
      if (!wAmount) fe("withholding_amount", "is required");
      else if (!MONEY.test(wAmount) || cents(wAmount) <= 0n)
        fe("withholding_amount", "must be more than 0, with at most 2 decimals");
      if (wNumber && wDate && wAmount)
        withholding = { number: wNumber, date: wDate, amount: text(cents(wAmount)) };
    }
  }
  if (counter && b.allocations) fe("allocations", "the counter allocates oldest first");
  if (counter && !b.branch_id) fe("branch_id", "is required at the counter");
  if (errors.length) return invalid(errors);

  const customer = mockCustomer(b.customer_id!);
  if (!customer) return invalid([{ field: "customer_id", message: "no such customer" }]);
  const branchId = b.branch_id ?? customer.home_branch_id;
  if (!branchId)
    return invalid([{ field: "branch_id", message: "the customer has no home branch: give one" }]);
  if (counter && !counterBranches(me).includes(branchId))
    return err(403, "FORBIDDEN", "You don't take payments at that branch.");
  const journal = journalFor(method!, branchId);
  if (!journal)
    return err(
      409,
      "PAYMENT_ACCOUNTS",
      `${branchName(branchId)} has no ${method === "cash" ? "cash till" : "journal"} for ${method}`,
    );
  if (reference && !b.confirm_duplicate) {
    const earlier = state.payments.find(
      (p) => !p.reversal && p.reference && squash(p.reference) === squash(reference),
    );
    if (earlier) {
      const e = dto(earlier, false);
      return err(
        409,
        "DUPLICATE_REFERENCE",
        `${reference} is already recorded on ${e.date} as ${e.code} (${e.customer_name}, KES ${e.amount}): confirm if this is a different payment`,
      );
    }
  }
  const sum = cents(amount) + (withholding ? cents(withholding.amount) : 0n);
  let allocations: Array<{ line_id: string; amount: bigint }> | null = null;
  if (b.allocations) {
    const open = openInvoices(customer.id);
    const bad: FieldErr[] = [];
    let used = 0n;
    allocations = [];
    b.allocations.forEach((a, i) => {
      const inv = open.find((o) => o.line_id === a.line_id);
      if (!inv) return bad.push({ field: `allocations.${i}.line_id`, message: "is not open" });
      if (!MONEY.test(a.amount ?? ""))
        return bad.push({ field: `allocations.${i}.amount`, message: "must be an amount" });
      const c = cents(a.amount);
      if (c > cents(inv.balance_due))
        return bad.push({
          field: `allocations.${i}.amount`,
          message: `is more than ${inv.document} owes (${inv.balance_due})`,
        });
      used += c;
      if (c > 0n) allocations!.push({ line_id: a.line_id, amount: c });
    });
    if (used > sum) bad.push({ field: "allocations", message: "add up to more than the payment" });
    if (bad.length) return invalid(bad);
  }
  return record({
    customerId: customer.id,
    branchId,
    journalId: b.journal_id ?? journal.id,
    method: method!,
    date,
    amount: text(cents(amount)),
    reference,
    paidBy: b.paid_by?.trim() || null,
    chequeBank,
    chequeDate,
    withholding,
    note: b.note?.trim() || null,
    atCounter: counter,
    by: me,
    at: new Date().toISOString(),
    allocations,
  });
}

function canRead(me: Me, r: Rec) {
  return readsAll(me) || counterBranches(me).includes(r.branch_id);
}

export const financePaymentsHandlers = [
  http.get("*/api/v1/finance/payments/by-reference", ({ request }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!readsAll(me) && counterBranches(me).length === 0)
      return json(err(403, "FORBIDDEN", "You need finance.read."));
    const ref = squash(new URL(request.url).searchParams.get("reference") ?? "");
    return HttpResponse.json(
      ref
        ? state.payments
            .filter((p) => p.reference && squash(p.reference) === ref && canRead(me, p))
            .map((p) => dto(p, false))
        : [],
    );
  }),

  http.get("*/api/v1/finance/payments", ({ request }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!readsAll(me) && counterBranches(me).length === 0)
      return json(err(403, "FORBIDDEN", "You need finance.read."));
    const q = new URL(request.url).searchParams;
    const search = q.get("search")?.trim().toLowerCase();
    const from = q.get("from");
    const to = q.get("to");
    const limit = Math.min(Number(q.get("limit") ?? 50) || 50, 200);
    let list = state.payments
      .filter((p) => canRead(me, p))
      .map((p) => dto(p, false))
      .filter(
        (p) =>
          (!q.get("method") || p.method === q.get("method")) &&
          (!q.get("status") || p.status === q.get("status")) &&
          (!q.get("customer_id") || p.customer_id === q.get("customer_id")) &&
          (!q.get("branch_id") || p.branch_id === q.get("branch_id")) &&
          (!from || p.date >= from) &&
          (!to || p.date <= to) &&
          (!search ||
            p.code.toLowerCase().includes(search) ||
            p.reference?.toLowerCase().includes(search) ||
            p.customer_name.toLowerCase().includes(search) ||
            p.customer_code.toLowerCase().includes(search)),
      )
      .sort((a, b) => b.recorded_at.localeCompare(a.recorded_at));
    const after = q.get("after");
    if (after) list = list.slice(list.findIndex((p) => p.id === after) + 1);
    const page = list.slice(0, limit);
    return HttpResponse.json({
      items: page,
      next_cursor: list.length > limit ? page[page.length - 1]!.id : null,
    });
  }),

  http.post("*/api/v1/finance/payments", async ({ request }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Create;
    return withKey(request, () => {
      const r = checkCreate(body, me);
      return "status" in r ? r : { status: 201, body: dto(r, true) };
    });
  }),

  http.get("*/api/v1/finance/payments/:id", ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    const r = state.payments.find((p) => p.id === params.id);
    if (!r || !canRead(me, r)) return json(err(404, "NOT_FOUND", "payment not found"));
    return HttpResponse.json(dto(r, true));
  }),

  http.post("*/api/v1/finance/payments/:id/reallocate", async ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Schemas["PaymentReallocateRequest"];
    return withKey(request, () => {
      if (!manages(me)) return err(403, "FORBIDDEN", "You need finance.manage.");
      const r = state.payments.find((p) => p.id === params.id);
      if (!r) return err(404, "NOT_FOUND", "payment not found");
      if (r.version !== body.expected_version)
        return err(409, "VERSION_CONFLICT", "the payment changed since you read it");
      if (r.reversal) return err(409, "INVALID_STATE", "a reversed payment is not re-allocated");
      const reason = body.reason?.trim() || "Re-allocated";
      for (const m of activeMatches(r)) unmatchMock(m.id, reason);
      const open = openInvoices(r.customer_id);
      let allocations: Array<{ line_id: string; amount: bigint }>;
      if (body.allocations) {
        allocations = [];
        let used = 0n;
        for (const [i, a] of body.allocations.entries()) {
          const inv = open.find((o) => o.line_id === a.line_id);
          const c = MONEY.test(a.amount ?? "") ? cents(a.amount) : -1n;
          if (!inv || c < 0n || c > cents(inv.balance_due))
            return invalid([
              { field: `allocations.${i}.amount`, message: "is more than the invoice owes" },
            ]);
          used += c;
          if (c > 0n) allocations.push({ line_id: a.line_id, amount: c });
        }
        if (used > total(r))
          return invalid([{ field: "allocations", message: "add up to more than the payment" }]);
      } else {
        allocations = oldestFirst(total(r), open);
      }
      for (const a of allocations) matchMockLines(a.line_id, r.credit_line_id, text(a.amount));
      r.version += 1;
      return { status: 200, body: dto(r, true) };
    });
  }),

  http.post("*/api/v1/finance/payments/:id/reverse", async ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Schemas["PaymentReverseRequest"];
    return withKey(request, () => {
      if (!manages(me)) return err(403, "FORBIDDEN", "You need finance.manage.");
      const r = state.payments.find((p) => p.id === params.id);
      if (!r) return err(404, "NOT_FOUND", "payment not found");
      const reason = body.reason?.trim();
      const date = body.date?.trim() || today();
      const bad: FieldErr[] = [];
      if (!reason) bad.push({ field: "reason", message: "is required" });
      // As the API: a cheque says why; only a cheque bounces; anything else is a mistake.
      const kind = body.kind?.trim() || null;
      if (kind && kind !== "bounced" && kind !== "entered_in_error")
        bad.push({ field: "kind", message: "is bounced or entered_in_error" });
      else if (r.method === "cheque" && !kind)
        bad.push({
          field: "kind",
          message: "is required for a cheque: bounced or entered_in_error",
        });
      else if (r.method !== "cheque" && kind === "bounced")
        bad.push({ field: "kind", message: "only a cheque bounces" });
      if (!DATE.test(date)) bad.push({ field: "date", message: "must be a date, YYYY-MM-DD" });
      else if (date > today()) bad.push({ field: "date", message: "is after today" });
      else if (date < r.date) bad.push({ field: "date", message: "is before the payment" });
      if (bad.length) return invalid(bad);
      if (r.version !== body.expected_version)
        return err(409, "VERSION_CONFLICT", "the payment changed since you read it");
      if (r.reversal) return err(409, "ALREADY_REVERSED", "this payment is already reversed");
      for (const m of activeMatches(r)) unmatchMock(m.id, `Payment ${r.code} reversed: ${reason}`);
      const mirror = reverseMockEntry(r.entry_id, date, reason!);
      r.reversal = {
        by: me.display_name,
        at: new Date().toISOString(),
        reason: reason!,
        kind: kind === "bounced" ? "bounced" : "entered_in_error",
        entry_id: mirror.id,
        entry_code: mirror.code,
      };
      r.version += 1;
      return { status: 200, body: dto(r, true) };
    });
  }),

  http.get("*/api/v1/finance/customers/:id/open-invoices", ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!readsAll(me) && counterBranches(me).length === 0)
      return json(err(403, "FORBIDDEN", "You need finance.read or finance.counter."));
    const c = mockCustomer(String(params.id));
    if (!c) return json(err(404, "NOT_FOUND", "customer not found"));
    const invoices = openInvoices(c.id);
    return HttpResponse.json({
      invoices,
      owed: text(invoices.reduce((t, i) => t + cents(i.balance_due), 0n)),
      on_account: text(onAccountOf(c.id)),
    });
  }),
];
