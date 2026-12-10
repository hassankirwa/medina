//! Mock M-Pesa and bank statement matching and the cheque register (plan `finance` phase 6;
//! designs F7, F8). Like the API: finance (`finance.manage`) imports a statement into the
//! M-Pesa or a bank journal, matches, bounces and sets aside; finance, the director and the
//! auditor read. A line is kept once per journal (reference, date, amount). On import: a
//! payment already recorded with the reference is linked; an account number (M-Pesa) or a
//! `CUS-…` in the details (bank) that is a customer's code records their payment at once,
//! oldest first; a contact's phone or a customer's name is suggested; money out naming an
//! unreversed cheque is suggested as a bounce. Seeded with an earlier M-Pesa and bank
//! statement whose lines record no new entries, so the other mocks keep their entry numbers.
//! Every name, phone, reference and amount is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomer, mockCustomers, parseCsv } from "./customers";
import { mockJournals } from "./finance";
import {
  bounceMockPayment,
  bumpMockPayment,
  mockPaymentBrief,
  mockPaymentIds,
  statementPayment,
} from "./financePayments";
import { personas } from "./personas";

type Line = Schemas["StatementFileLineDto"];
type Import = Schemas["StatementImportDto"];
type Reason = Schemas["MatchReasonDto"];
type Source = Schemas["StatementSourceDto"];
type FieldErr = { field: string; message: string };

interface ChequeSteps {
  banked_on: string | null;
  cleared_on: string | null;
}

let state: {
  imports: Import[];
  lines: Line[];
  cheques: Map<string, ChequeSteps>;
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
} = { imports: [], lines: [], cheques: new Map(), keys: new Map(), seq: 0 };

const CONFIDENCE: Record<Reason, number> = {
  reference: 100,
  account_ref: 100,
  code_in_details: 100,
  by_hand: 100,
  phone: 80,
  bounce: 80,
  name: 60,
};

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
const journalOf = (code: string) => mockJournals().find((j) => j.code === code)!;

function nextId(): string {
  state.seq += 1;
  return `c9000000-0000-4000-8000-${String(state.seq).padStart(12, "0")}`;
}

const today = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};

const codeKey = (t: string) => t.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
const digits = (t: string) => t.replace(/\D/g, "").replace(/^0+/, "");
const cents = (v: string) => {
  const neg = v.startsWith("-");
  const [i, f = ""] = (neg ? v.slice(1) : v).split(".");
  const c = BigInt(i || "0") * 100n + BigInt((f + "00").slice(0, 2));
  return neg ? -c : c;
};
const text = (c: bigint) => {
  const neg = c < 0n;
  const a = neg ? -c : c;
  return `${neg ? "-" : ""}${a / 100n}.${String(a % 100n).padStart(2, "0")}`;
};

// ---- reading a file, as `statement_files.rs` does ----

interface ReadLine {
  row: number;
  date: string;
  time: string | null;
  reference: string;
  details: string | null;
  phone: string | null;
  payer: string | null;
  account: string | null;
  amount: string;
}

function phoneOf(raw: string): string | null {
  if (/[xX*]/.test(raw)) return null;
  let d = raw.replace(/\D/g, "");
  if (d.startsWith("254")) d = d.slice(3);
  else if (d.startsWith("0")) d = d.slice(1);
  return d.length === 9 && /^[17]/.test(d) ? `+254${d}` : null;
}

function dateOf(raw: string): { date: string; time: string | null } | null {
  const t = raw.trim();
  let m = /^(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{2}):(\d{2})(?::(\d{2}))?)?/.exec(t);
  if (m)
    return {
      date: `${m[1]}-${m[2]}-${m[3]}`,
      time: m[4] ? `${m[4]}:${m[5]}:${m[6] ?? "00"}` : null,
    };
  m = /^(\d{1,2})\/(\d{1,2})\/(\d{4})/.exec(t);
  if (m) return { date: `${m[3]}-${m[2]!.padStart(2, "0")}-${m[1]!.padStart(2, "0")}`, time: null };
  return null;
}

function money(raw: string | undefined): bigint {
  const t = (raw ?? "").replace(/[,\s]/g, "");
  return /^\d+(\.\d{1,2})?$/.test(t) ? cents(t) : 0n;
}

function readFile(
  body: string,
): { lines: ReadLine[]; unreadable: Array<{ row: number; reason: string }> } | FieldErr {
  const rows = parseCsv(body);
  const at = rows
    .slice(0, 30)
    .findIndex((r) => r.some((c) => /^(receipt no\.?|transaction date)$/i.test(c.trim())));
  if (at < 0)
    return { field: "columns.reference", message: "no header row with a reference and a date" };
  const head = rows[at]!.map((c) => c.trim().toLowerCase());
  const col = (...names: string[]) => head.findIndex((h) => names.includes(h));
  const c = {
    reference: col("receipt no.", "receipt no", "reference"),
    date: col("completion time", "transaction date"),
    details: col("details", "transaction details"),
    status: col("transaction status"),
    paidIn: col("paid in", "money in"),
    out: col("withdrawn", "money out"),
    party: col("other party info"),
    account: col("a/c no.", "account no."),
  };
  const lines: ReadLine[] = [];
  const unreadable: Array<{ row: number; reason: string }> = [];
  rows.slice(at + 1).forEach((r, i) => {
    const row = at + i + 2;
    if (r.every((x) => !x.trim())) return;
    const status = c.status >= 0 ? (r[c.status] ?? "").trim() : "";
    if (status && status.toLowerCase() !== "completed") {
      unreadable.push({ row, reason: `Status ${status}: only completed transactions are read` });
      return;
    }
    const when = dateOf(r[c.date] ?? "");
    const reference = (r[c.reference] ?? "").trim();
    if (!when || !reference) {
      unreadable.push({ row, reason: "No date or reference" });
      return;
    }
    const amount = money(r[c.paidIn]) - money(r[c.out]);
    if (amount === 0n) return;
    const party = c.party >= 0 ? (r[c.party] ?? "").trim() : "";
    const [num, name] = party.includes(" - ") ? party.split(" - ") : [party, ""];
    lines.push({
      row,
      date: when.date,
      time: when.time,
      reference,
      details: c.details >= 0 ? (r[c.details] ?? "").trim() || null : null,
      phone: num ? phoneOf(num) : null,
      payer: name?.trim() || null,
      account: c.account >= 0 ? (r[c.account] ?? "").trim() || null : null,
      amount: text(amount),
    });
  });
  return { lines, unreadable };
}

// ---- matching ----

function payments() {
  return mockPaymentIds().map((id) => mockPaymentBrief(id)!);
}

function linked(paymentId: string) {
  return state.lines.some(
    (l) => l.payment_id === paymentId && (l.status === "matched" || l.status === "bounced"),
  );
}

function classify(
  source: Source,
  l: ReadLine,
): { status: Line["status"]; customer?: string; reason?: Reason; payment?: string } {
  const moneyIn = !l.amount.startsWith("-");
  if (moneyIn) {
    const earlier = payments().find(
      (p) =>
        p.reference?.trim().toUpperCase() === l.reference.toUpperCase() &&
        !p.reversed_at &&
        cents(p.amount) === cents(l.amount) &&
        !linked(p.id),
    );
    if (earlier)
      return {
        status: "matched",
        customer: earlier.customer_id,
        reason: "reference",
        payment: earlier.id,
      };
    const byCode = (key: string) => {
      const found = mockCustomers().filter(
        (c) => codeKey(c.code) === key || (c.legacy_code && codeKey(c.legacy_code) === key),
      );
      return found.length === 1 ? found[0] : undefined;
    };
    const acc = l.account ? byCode(codeKey(l.account)) : undefined;
    if (acc) return { status: "suggested", customer: acc.id, reason: "account_ref" };
    const inDetails = source === "bank" ? /CUS[\s\-.#:]*(\d+)/i.exec(l.details ?? "") : null;
    const coded = inDetails ? byCode(`CUS${inDetails[1]}`) : undefined;
    if (coded) return { status: "suggested", customer: coded.id, reason: "code_in_details" };
    if (l.phone) {
      const found = mockCustomers().filter((c) =>
        c.contacts.some((x) => x.phone_normalized === l.phone),
      );
      if (found.length === 1)
        return { status: "suggested", customer: found[0]!.id, reason: "phone" };
    }
    if (source === "bank" && l.details) {
      const d = l.details.toUpperCase();
      const found = mockCustomers().filter((c) => {
        const short = c.name.toUpperCase().replace(/\s+(LTD|LIMITED|CO|COMPANY|PLC)\.?$/, "");
        return short.length >= 5 && d.includes(short);
      });
      if (found.length === 1)
        return { status: "suggested", customer: found[0]!.id, reason: "name" };
    }
  } else if (source === "bank") {
    const chq = /CHQ[\s\-.#:]*(\d+)/i.exec(l.details ?? "");
    const p = chq
      ? payments().find(
          (x) =>
            x.method === "cheque" &&
            !x.reversed_at &&
            cents(x.amount) === -cents(l.amount) &&
            digits(x.reference ?? "") === digits(chq[1]!) &&
            !linked(x.id),
        )
      : undefined;
    if (p) return { status: "suggested", customer: p.customer_id, reason: "bounce", payment: p.id };
  }
  return { status: "unmatched" };
}

function setCustomer(l: Line, id: string | null) {
  const c = id ? mockCustomer(id) : undefined;
  l.customer_id = c?.id ?? null;
  l.customer_code = c?.code ?? null;
  l.customer_name = c?.name ?? null;
}

function setPayment(l: Line, id: string | null) {
  l.payment_id = id;
  l.payment_code = id ? (mockPaymentBrief(id)?.code ?? null) : null;
}

function decide(l: Line, by: Me) {
  if (l.status !== "unmatched" && l.status !== "suggested") l.open_amount = "0.00";
  l.decided_by_name = by.display_name;
  l.decided_at = new Date().toISOString();
  l.version += 1;
}

function recordFromLine(l: Line, customer: string, reason: Reason, by: Me) {
  const p = statementPayment({
    customerId: customer,
    journalId: l.journal_id,
    method: l.source === "mpesa" ? "mpesa" : "bank_transfer",
    date: l.date,
    amount: l.amount,
    reference: l.reference,
    paidBy: [l.payer_name, l.payer_phone].filter(Boolean).join(" ") || null,
    by,
    allocations: null,
  });
  l.status = "matched";
  setCustomer(l, customer);
  setPayment(l, p.id);
  l.reason = reason;
  l.confidence = CONFIDENCE[reason];
  decide(l, by);
}

function importFile(p: {
  journalCode: string;
  fileName: string;
  body: string;
  by: Me;
  at: string;
}): Import | FieldErr {
  const j = journalOf(p.journalCode);
  const source = j.kind as Source;
  const read = readFile(p.body);
  if ("field" in read) return read;
  const id = nextId();
  const kept: Line[] = [];
  for (const r of read.lines) {
    const seen = state.lines.some(
      (l) =>
        l.journal_id === j.id &&
        l.reference.toUpperCase() === r.reference.toUpperCase() &&
        l.date === r.date &&
        cents(l.amount) === cents(r.amount),
    );
    if (seen) continue;
    const found = classify(source, r);
    const line: Line = {
      id: nextId(),
      import_id: id,
      journal_id: j.id,
      journal_name: j.name,
      source,
      row: r.row,
      date: r.date,
      time: r.time,
      reference: r.reference,
      details: r.details,
      payer_phone: r.phone,
      payer_name: r.payer,
      account_ref: r.account,
      amount: r.amount,
      status: found.status,
      customer_id: null,
      customer_code: null,
      customer_name: null,
      reason: found.reason ?? null,
      confidence: found.reason ? CONFIDENCE[found.reason] : null,
      payment_id: null,
      payment_code: null,
      set_aside_reason: null,
      decided_by_name: found.status === "matched" ? p.by.display_name : null,
      decided_at: found.status === "matched" ? p.at : null,
      open_amount: found.status === "unmatched" || found.status === "suggested" ? r.amount : "0.00",
      parts: [],
      version: 1,
    };
    setCustomer(line, found.customer ?? null);
    setPayment(line, found.payment ?? null);
    state.lines.push(line);
    kept.push(line);
  }
  const file: Import = {
    id,
    source,
    journal_id: j.id,
    journal_name: j.name,
    file_name: p.fileName,
    lines_read: read.lines.length,
    lines_new: kept.length,
    lines_skipped: read.lines.length - kept.length,
    unreadable: read.unreadable,
    imported_by_name: p.by.display_name,
    imported_at: p.at,
    lines: [],
  };
  state.imports.push(file);
  for (const l of kept) {
    if (l.status === "suggested" && (l.reason === "account_ref" || l.reason === "code_in_details"))
      recordFromLine(l, l.customer_id!, l.reason, p.by);
  }
  return { ...file, lines: kept.map((l) => ({ ...l })) };
}

export function resetFinanceMatching(): void {
  state = { imports: [], lines: [], cheques: new Map(), keys: new Map(), seq: 0 };
  const finance = meOf("finance");
  importFile({
    journalCode: "MPESA",
    fileName: "mpesa-statement-02-dec-2026.csv",
    by: finance,
    at: "2026-12-03T08:10:00Z",
    body: [
      "Receipt No.,Completion Time,Details,Transaction Status,Paid In,Withdrawn,Other Party Info,A/C No.",
      "QK7X2ABC9D,2026-12-02 09:41:10,Pay Bill from 254712000412 - AMINA HASSAN Acc. INV-0168,Completed,12400.00,,254712000412 - AMINA HASSAN,INV-0168",
      "QK8A1REH2Z,2026-12-02 14:05:33,Pay Bill from 254712000230 - REHEMA ALI Acc. COAST,Completed,2500.00,,254712000230 - REHEMA ALI,COAST",
      "QK8B7UNK3Y,2026-12-02 16:22:08,Pay Bill from 254799000471 - JOHN K. Acc. 4471,Completed,900.00,,254799000471 - JOHN K.,4471",
      "QK8B7UNK3Z,2026-12-02 16:22:09,Pay Bill Charge,Completed,,22.00,,",
    ].join("\r\n"),
  });
  importFile({
    journalCode: "BANK",
    fileName: "kcb-4417-03-06-dec-2026.csv",
    by: finance,
    at: "2026-12-07T07:45:00Z",
    body: [
      "Transaction Date,Value Date,Transaction Details,Reference,Money Out,Money In",
      "03/12/2026,03/12/2026,UHURU CLINIC TRANSFER,FT26337XXXXX,,3500.00",
      "04/12/2026,04/12/2026,COAST CARE PHARMACY LTD EFT,FT26338CCP01,,6000.00",
      "06/12/2026,06/12/2026,CHQ 004512 RETURNED UNPAID REFER TO DRAWER,CHQ004512,9500.00,",
      "04/12/2026,04/12/2026,LEDGER FEES,CHG120804,350.00,",
    ].join("\r\n"),
  });
  // Already decided before this session: the charge set aside, the Lakeview cheque bounced.
  const charge = state.lines.find((l) => l.reference === "QK8B7UNK3Z")!;
  charge.status = "set_aside";
  charge.set_aside_reason = "Bank or M-Pesa charges";
  decide(charge, finance);
  const returned = state.lines.find((l) => l.reference === "CHQ004512")!;
  const lakeview = payments().find((p) => p.method === "cheque" && p.reference === "004512")!;
  returned.status = "bounced";
  returned.reason = "bounce";
  returned.confidence = CONFIDENCE.bounce;
  setCustomer(returned, lakeview.customer_id);
  setPayment(returned, lakeview.id);
  decide(returned, finance);
  state.cheques.set(lakeview.id, { banked_on: "2026-12-04", cleared_on: null });
}
// Seeded on load like the other finance mocks, after the payments mock it links to.
resetFinanceMatching();

/** Every statement line, live: the month-end checklist counts those still open. */
export function mockStatementLines(): Line[] {
  return state.lines;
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
      request_id: `mock-${Math.random().toString(16).slice(2, 10)}`,
      details: fields ? { fields } : {},
    },
  };
}

const json = (r: { status: number; body: unknown }) =>
  HttpResponse.json(r.body as never, { status: r.status });
const invalid = (fields: FieldErr[]) => err(422, "VALIDATION_FAILED", "Check the fields.", fields);
const has = (me: Me, p: string) => me.organization_permissions.includes(p);
const manages = (me: Me) => has(me, "finance.manage");
const reads = (me: Me) => manages(me) || has(me, "finance.read") || has(me, "finance.approve");

function guard(request: Request, write: boolean): Me | ReturnType<typeof err> {
  const me = who(request);
  if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
  if (write ? !manages(me) : !reads(me))
    return err(403, "FORBIDDEN", write ? "You need finance.manage." : "You need finance.read.");
  return me;
}

const isErr = (x: Me | ReturnType<typeof err>): x is ReturnType<typeof err> => "status" in x;

/** An open line at the version given; a retry of the same decision returns the line. */
function openLine(
  id: string,
  version: number,
  done: Line["status"],
): Line | ReturnType<typeof err> {
  const l = state.lines.find((x) => x.id === id);
  if (!l) return err(404, "NOT_FOUND", "statement line not found");
  if (l.status === done && l.version === version + 1) return l;
  if (l.version !== version)
    return err(409, "VERSION_CONFLICT", "the line changed since you read it");
  if (l.status !== "unmatched" && l.status !== "suggested")
    return err(409, "INVALID_STATE", `this line is already ${l.status.replace("_", " ")}`);
  return l;
}

function cheque(id: string): Schemas["ChequeDto"] {
  const p = mockPaymentBrief(id)!;
  const steps = state.cheques.get(id) ?? { banked_on: null, cleared_on: null };
  return {
    payment_id: p.id,
    payment_code: p.code,
    number: p.reference ?? "",
    bank: p.cheque_bank,
    customer_id: p.customer_id,
    customer_name: p.customer_name,
    amount: p.amount,
    received_on: p.date,
    banked_on: steps.banked_on,
    cleared_on: steps.cleared_on,
    bounced_at: p.reversal_kind === "bounced" ? p.reversed_at : null,
    reversed_at: p.reversed_at,
    reversal_kind: p.reversal_kind,
    version: p.version,
  };
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;

export const financeMatchingHandlers = [
  http.post("*/api/v1/finance/statement-imports", async ({ request }) => {
    const me = guard(request, true);
    if (isErr(me)) return json(me);
    const url = new URL(request.url);
    const journalId = url.searchParams.get("journal_id") ?? "";
    const fileName = (url.searchParams.get("file_name") ?? "").trim();
    const j = mockJournals().find((x) => x.id === journalId && x.active);
    const bad: FieldErr[] = [];
    if (!j || (j.kind !== "mpesa" && j.kind !== "bank"))
      bad.push({ field: "journal_id", message: "is not an active M-Pesa or bank journal" });
    if (!fileName) bad.push({ field: "file_name", message: "is 1 to 255 characters" });
    if (bad.length) return json(invalid(bad));
    if (!/\.csv$/i.test(fileName))
      return json(invalid([{ field: "file", message: "the mock reads .csv statements only" }]));
    const r = importFile({
      journalCode: j!.code,
      fileName,
      body: await request.text(),
      by: me,
      at: new Date().toISOString(),
    });
    if ("field" in r) return json(invalid([r]));
    return json({ status: 201, body: r });
  }),

  http.get("*/api/v1/finance/statement-imports", ({ request }) => {
    const me = guard(request, false);
    if (isErr(me)) return json(me);
    const journal = new URL(request.url).searchParams.get("journal_id");
    const items = state.imports
      .filter((i) => !journal || i.journal_id === journal)
      .slice()
      .reverse();
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.get("*/api/v1/finance/statement-imports/:id", ({ request, params }) => {
    const me = guard(request, false);
    if (isErr(me)) return json(me);
    const i = state.imports.find((x) => x.id === params.id);
    if (!i) return json(err(404, "NOT_FOUND", "statement import not found"));
    return HttpResponse.json({ ...i, lines: state.lines.filter((l) => l.import_id === i.id) });
  }),

  http.get("*/api/v1/finance/statement-lines", ({ request }) => {
    const me = guard(request, false);
    if (isErr(me)) return json(me);
    const q = new URL(request.url).searchParams;
    const items = state.lines
      .filter(
        (l) =>
          (!q.get("journal_id") || l.journal_id === q.get("journal_id")) &&
          (!q.get("import_id") || l.import_id === q.get("import_id")) &&
          (!q.get("status") || l.status === q.get("status")),
      )
      .slice()
      .sort((a, b) => (a.date === b.date ? b.row - a.row : b.date.localeCompare(a.date)));
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.get("*/api/v1/finance/statement-lines/:id", ({ request, params }) => {
    const me = guard(request, false);
    if (isErr(me)) return json(me);
    const l = state.lines.find((x) => x.id === params.id);
    return l ? HttpResponse.json(l) : json(err(404, "NOT_FOUND", "statement line not found"));
  }),

  http.post("*/api/v1/finance/statement-lines/:id/match", async ({ request, params }) => {
    const me = guard(request, true);
    if (isErr(me)) return json(me);
    const key = request.headers.get("Idempotency-Key");
    if (!key) return json(err(422, "VALIDATION_FAILED", "Idempotency-Key is required"));
    const seen = state.keys.get(key);
    if (seen) return json(seen);
    const body = (await request.json()) as Schemas["StatementLineMatchRequest"];
    const r = ((): { status: number; body: unknown } => {
      const l = openLine(String(params.id), body.expected_version, "matched");
      if ("status" in l && "body" in l) return l;
      if (l.status === "matched") return { status: 200, body: l };
      if (l.amount.startsWith("-") || l.reason === "bounce")
        return err(409, "NOT_MONEY_IN", "money out is not a customer payment");
      const customer = body.customer_id ?? l.customer_id;
      if (!customer || !mockCustomer(customer))
        return invalid([{ field: "customer_id", message: "is required" }]);
      const reason: Reason = customer === l.customer_id && l.reason ? l.reason : "by_hand";
      const earlier = payments().find(
        (p) =>
          p.reference?.toUpperCase() === l.reference.toUpperCase() &&
          p.customer_id === customer &&
          !p.reversed_at &&
          cents(p.amount) === cents(l.amount) &&
          !linked(p.id),
      );
      if (earlier) {
        l.status = "matched";
        setCustomer(l, customer);
        setPayment(l, earlier.id);
        l.reason = "reference";
        l.confidence = 100;
        decide(l, me);
      } else {
        recordFromLine(l, customer, reason, me);
      }
      return { status: 200, body: { ...l } };
    })();
    if (r.status < 500) state.keys.set(key, r);
    return json(r);
  }),

  http.post("*/api/v1/finance/statement-lines/:id/split", async ({ request, params }) => {
    const me = guard(request, true);
    if (isErr(me)) return json(me);
    const key = request.headers.get("Idempotency-Key");
    if (!key) return json(err(422, "VALIDATION_FAILED", "Idempotency-Key is required"));
    const seen = state.keys.get(key);
    if (seen) return json(seen);
    const body = (await request.json()) as Schemas["StatementLineSplitRequest"];
    const r = ((): { status: number; body: unknown } => {
      const l = openLine(String(params.id), body.expected_version, "matched");
      if ("status" in l && "body" in l) return l;
      if (l.status === "matched") return { status: 200, body: l };
      if (l.amount.startsWith("-") || l.reason === "bounce")
        return err(409, "NOT_MONEY_IN", "only money in is split across customers");
      const live = (l.parts ?? []).some((p) => !p.undone_at);
      const parts = body.parts ?? [];
      if (parts.length < (live ? 1 : 2))
        return invalid([{ field: "parts", message: "split between 2 and 20 customers" }]);
      const ids = new Set(parts.map((p) => p.customer_id));
      if (ids.size !== parts.length || parts.some((p) => !mockCustomer(p.customer_id)))
        return invalid([{ field: "parts", message: "each customer once" }]);
      const total = parts.reduce((t, p) => t + cents(p.amount), 0n);
      if (total !== cents(l.open_amount))
        return invalid([
          { field: "parts", message: `must add up to ${l.open_amount}, what is open on the line` },
        ]);
      for (const part of parts) {
        const p = statementPayment({
          customerId: part.customer_id,
          journalId: l.journal_id,
          method: l.source === "mpesa" ? "mpesa" : "bank_transfer",
          date: l.date,
          amount: part.amount,
          reference: l.reference,
          paidBy: [l.payer_name, l.payer_phone].filter(Boolean).join(" ") || null,
          by: me,
          allocations: null,
        });
        const c = mockCustomer(part.customer_id)!;
        l.parts = [
          ...(l.parts ?? []),
          {
            payment_id: p.id,
            payment_code: mockPaymentBrief(p.id)?.code ?? "",
            customer_id: c.id,
            customer_name: c.name,
            amount: part.amount,
            undone_at: null,
          },
        ];
      }
      const first = parts[0]!;
      l.status = "matched";
      setCustomer(l, first.customer_id);
      setPayment(l, l.parts!.find((p) => p.customer_id === first.customer_id)!.payment_id);
      l.reason = "by_hand";
      l.confidence = CONFIDENCE.by_hand;
      decide(l, me);
      return { status: 200, body: { ...l } };
    })();
    if (r.status < 500) state.keys.set(key, r);
    return json(r);
  }),

  http.post("*/api/v1/finance/statement-lines/:id/bounce", async ({ request, params }) => {
    const me = guard(request, true);
    if (isErr(me)) return json(me);
    const body = (await request.json()) as Schemas["StatementLineBounceRequest"];
    const l = openLine(String(params.id), body.expected_version, "bounced");
    if ("status" in l && "body" in l) return json(l);
    if (l.status === "bounced") return HttpResponse.json(l);
    if (l.reason !== "bounce" || !l.payment_id)
      return json(err(409, "NOT_A_BOUNCE", "no cheque was found for this line"));
    bounceMockPayment(
      l.payment_id,
      l.date,
      `Cheque returned unpaid: ${l.details ?? l.reference}`,
      me,
    );
    l.status = "bounced";
    setPayment(l, l.payment_id);
    decide(l, me);
    return HttpResponse.json(l);
  }),

  http.post("*/api/v1/finance/statement-lines/:id/set-aside", async ({ request, params }) => {
    const me = guard(request, true);
    if (isErr(me)) return json(me);
    const body = (await request.json()) as Schemas["StatementLineSetAsideRequest"];
    const reason = body.reason?.trim();
    if (!reason) return json(invalid([{ field: "reason", message: "is required" }]));
    if (reason.length > 500)
      return json(invalid([{ field: "reason", message: "is at most 500 characters" }]));
    const l = openLine(String(params.id), body.expected_version, "set_aside");
    if ("status" in l && "body" in l) return json(l);
    if (l.status === "set_aside") return HttpResponse.json(l);
    l.status = "set_aside";
    l.set_aside_reason = reason;
    decide(l, me);
    return HttpResponse.json(l);
  }),

  http.get("*/api/v1/finance/cheques", ({ request }) => {
    const me = guard(request, false);
    if (isErr(me)) return json(me);
    const open = new URL(request.url).searchParams.get("open") === "true";
    const items = mockPaymentIds()
      .map((id) => mockPaymentBrief(id)!)
      .filter((p) => p.method === "cheque")
      .map((p) => cheque(p.id))
      .filter((c) => !open || (!c.cleared_on && !c.reversed_at))
      .sort((a, b) => b.received_on.localeCompare(a.received_on));
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/finance/cheques/:id/:step", async ({ request, params }) => {
    const me = guard(request, true);
    if (isErr(me)) return json(me);
    const body = (await request.json()) as Schemas["ChequeStepRequest"];
    const p = mockPaymentBrief(String(params.id));
    if (!p || p.method !== "cheque") return json(err(404, "NOT_FOUND", "cheque not found"));
    const date = body.date?.trim() || today();
    if (!DATE.test(date))
      return json(invalid([{ field: "date", message: "must be a date such as 2026-12-10" }]));
    if (date > today()) return json(invalid([{ field: "date", message: "is in the future" }]));
    if (p.version !== body.expected_version)
      return json(err(409, "VERSION_CONFLICT", "the cheque changed since you read it"));
    if (p.reversed_at) return json(err(409, "INVALID_STATE", "this cheque bounced"));
    const steps = state.cheques.get(p.id) ?? { banked_on: null, cleared_on: null };
    if (steps.cleared_on) return json(err(409, "INVALID_STATE", "this cheque has cleared"));
    if (params.step === "banked") {
      if (date < p.date)
        return json(invalid([{ field: "date", message: "is before the cheque was received" }]));
      steps.banked_on = date;
    } else {
      if (!steps.banked_on) return json(err(409, "NOT_BANKED", "bank the cheque before it clears"));
      if (date < steps.banked_on)
        return json(invalid([{ field: "date", message: "is before the cheque was banked" }]));
      steps.cleared_on = date;
    }
    state.cheques.set(p.id, steps);
    bumpMockPayment(p.id);
    return HttpResponse.json(cheque(p.id));
  }),
];
