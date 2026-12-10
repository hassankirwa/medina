//! Mock payment runs and payables reads (plan `finance` phase 4.4; designs P3, P3p, P4). Like
//! the API: reading needs finance.read, .manage or .approve; proposing, cancelling and marking
//! paid need finance.manage; approving and sending back need finance.approve, never by the
//! proposer, and whoever approved a run doesn't mark it paid. Paying posts one entry per
//! supplier and settles its bills. Seeded over the bills mock's posted bills: PR-2026-00001
//! approved for Cosmos Pharma, PR-2026-00002 awaiting approval for Synthetic Supplies. Money is
//! whole cents in bigint. Every name and amount is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockJournals, postMockEntry } from "./finance";
import { owedMockBills, settleMockBill } from "./financeBills";
import { branches, personas } from "./personas";
import type { TaskSource } from "./taskSource";

type Run = Schemas["PaymentRunDto"];
type Supplier = Schemas["RunSupplierDto"];
type Bill = Schemas["BillDto"];
type FieldErr = { field: string; message: string };

interface State {
  runs: Run[];
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
  number: number;
}

let state: State;

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
const ORG = "Medina Remedies Limited (sample)";
/** The money account each paying journal credits. */
const MONEY_ACCOUNT: Record<string, string> = { BANK: "1020", MPESA: "1010" };

const cents = (v: string) => {
  const [i = "0", f = ""] = v.split(".");
  return BigInt(i) * 100n + BigInt((f + "00").slice(0, 2));
};
const text = (c: bigint) => {
  const n = c < 0n;
  const a = n ? -c : c;
  return `${n ? "-" : ""}${a / 100n}.${String(a % 100n).padStart(2, "0")}`;
};
const ago = (days: number) => new Date(Date.now() - days * 86_400_000).toISOString();
const today = () => ago(0).slice(0, 10);

function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-0000000c${state.seq.toString(16).padStart(4, "0")}`;
}

function journalOf(id: string) {
  return mockJournals().find((j) => j.id === id);
}

/** A run over these bills, each for what it owes now, grouped by supplier. */
function build(p: {
  bills: Bill[];
  journalId: string;
  payDate: string;
  dueBy: string;
  note: string | null;
  by: Me;
  at: string;
}): Run {
  state.number += 1;
  const j = journalOf(p.journalId)!;
  const suppliers = new Map<string, Supplier>();
  for (const b of p.bills) {
    const s = suppliers.get(b.supplier_id) ?? {
      supplier_id: b.supplier_id,
      supplier_code: b.supplier_code,
      supplier_name: b.supplier_name,
      amount: "0.00",
      entry_id: null,
      entry_code: null,
      reference: null,
      bills: [],
    };
    s.bills.push({
      bill_id: b.id,
      bill_code: b.code ?? "",
      supplier_invoice: b.supplier_invoice,
      bill_date: b.bill_date,
      due_date: b.due_date,
      amount: b.balance_due ?? b.total,
      balance_due: b.balance_due ?? b.total,
    });
    s.amount = text(cents(s.amount) + cents(b.balance_due ?? b.total));
    suppliers.set(b.supplier_id, s);
  }
  const list = [...suppliers.values()].sort((a, b) =>
    a.supplier_name.localeCompare(b.supplier_name),
  );
  return {
    id: nextId(),
    code: `PR-${p.payDate.slice(0, 4)}-${String(state.number).padStart(5, "0")}`,
    status: "awaiting_approval",
    journal_id: j.id,
    journal_code: j.code,
    journal_name: j.name,
    pay_date: p.payDate,
    due_by: p.dueBy,
    note: p.note,
    total: text(list.reduce((t, s) => t + cents(s.amount), 0n)),
    organization_name: ORG,
    proposed_by: p.by.user_id,
    proposed_by_name: p.by.display_name,
    proposed_at: p.at,
    approved_by: null,
    approved_by_name: null,
    approved_at: null,
    decision_comment: null,
    paid_by_name: null,
    paid_at: null,
    cancelled_by_name: null,
    cancelled_at: null,
    cancel_reason: null,
    version: 1,
    suppliers: list,
  };
}

export function resetFinanceRuns(): void {
  state = { runs: [], keys: new Map(), seq: 0, number: 0 };
  const finance = meOf("finance");
  const director = meOf("director");
  const bank = mockJournals().find((j) => j.code === "BANK")!.id;
  const owed = owedMockBills();
  const cosmos = owed.filter((b) => b.supplier_code === "SUP-COSMOS");
  const others = owed.filter((b) => b.supplier_code !== "SUP-COSMOS");
  if (cosmos.length) {
    const r = build({
      bills: cosmos,
      journalId: bank,
      payDate: today(),
      dueBy: cosmos[cosmos.length - 1]!.due_date,
      note: "Cosmos statement agreed by phone.",
      by: finance,
      at: ago(2),
    });
    Object.assign(r, {
      status: "approved",
      approved_by: director.user_id,
      approved_by_name: director.display_name,
      approved_at: ago(1),
      decision_comment: "Fine to pay.",
      version: 2,
    });
    state.runs.push(r);
  }
  if (others.length)
    state.runs.push(
      build({
        bills: others,
        journalId: bank,
        payDate: today(),
        dueBy: today(),
        note: null,
        by: finance,
        at: ago(0.2),
      }),
    );
}
resetFinanceRuns();

// ---- the bills a new run can pay ----

/** Bill ids on a run still open (awaiting approval or approved). */
function held(): Set<string> {
  return new Set(
    state.runs
      .filter((r) => r.status === "awaiting_approval" || r.status === "approved")
      .flatMap((r) => r.suppliers.flatMap((s) => s.bills.map((b) => b.bill_id))),
  );
}

function payable(dueBy: string | null): Bill[] {
  const busy = held();
  return owedMockBills().filter((b) => !busy.has(b.id) && (!dueBy || b.due_date <= dueBy));
}

// ---- HTTP ----

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const has = (me: Me, perm: string) => me.organization_permissions.includes(perm);
const reads = (me: Me) =>
  has(me, "finance.read") || has(me, "finance.manage") || has(me, "finance.approve");

function problem(status: number, code: string, message: string, fields: FieldErr[] = []) {
  return { status, body: { code, message, request_id: "mock-finance-runs", details: { fields } } };
}

function err(status: number, code: string, message: string, fields: FieldErr[] = []) {
  return HttpResponse.json(problem(status, code, message, fields).body, { status });
}

function idempotent(key: string | null, run: () => { status: number; body: unknown }) {
  if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
  const prior = state.keys.get(key);
  const res = prior ?? run();
  if (!prior && res.status < 500) state.keys.set(key, res);
  return HttpResponse.json(res.body as object, { status: res.status });
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;

function summary(r: Run): Schemas["RunSummaryDto"] {
  return {
    id: r.id,
    code: r.code,
    status: r.status,
    journal_name: r.journal_name,
    pay_date: r.pay_date,
    due_by: r.due_by,
    total: r.total,
    supplier_count: r.suppliers.length,
    bill_count: r.suppliers.reduce((t, s) => t + s.bills.length, 0),
    proposed_by_name: r.proposed_by_name,
    proposed_at: r.proposed_at,
  };
}

function payableDto(b: Bill): Schemas["PayableBillDto"] {
  return {
    bill_id: b.id,
    code: b.code ?? "",
    supplier_id: b.supplier_id,
    supplier_code: b.supplier_code,
    supplier_name: b.supplier_name,
    supplier_invoice: b.supplier_invoice,
    bill_date: b.bill_date,
    due_date: b.due_date,
    balance_due: b.balance_due ?? b.total,
  };
}

function propose(me: Me, body: Schemas["CreateRunRequest"]) {
  if (!has(me, "finance.manage")) return problem(403, "FORBIDDEN", "needs finance.manage");
  const fields: FieldErr[] = [];
  const j = journalOf(body.journal_id);
  if (!j || !j.active || !(j.kind === "bank" || j.kind === "mpesa"))
    fields.push({ field: "journal_id", message: "must be an active bank or M-Pesa journal" });
  if (!DATE.test(body.pay_date ?? "")) fields.push({ field: "pay_date", message: "YYYY-MM-DD" });
  if (!DATE.test(body.due_by ?? "")) fields.push({ field: "due_by", message: "YYYY-MM-DD" });
  if (fields.length) return problem(422, "VALIDATION_FAILED", "check the fields", fields);
  const open = payable(body.due_by);
  const picked = body.bill_ids ? open.filter((b) => body.bill_ids!.includes(b.id)) : open;
  if (body.bill_ids && picked.length !== body.bill_ids.length)
    return problem(409, "ON_ANOTHER_RUN", "a bill is not payable or is on another run");
  if (picked.length === 0) return problem(409, "NOTHING_DUE", "no posted bill is owed by then");
  const r = build({
    bills: picked,
    journalId: body.journal_id,
    payDate: body.pay_date,
    dueBy: body.due_by,
    note: body.note?.trim() || null,
    by: me,
    at: new Date().toISOString(),
  });
  state.runs.push(r);
  return { status: 201, body: structuredClone(r) };
}

function step(me: Me, r: Run, s: string, body: Schemas["RunStepRequest"]) {
  if (body.expected_version !== r.version)
    return problem(409, "VERSION_CONFLICT", "the run changed since you read it");
  const now = new Date().toISOString();
  const comment = body.comment?.trim() || null;
  const bump = (changes: Partial<Run>) => {
    Object.assign(r, changes, { version: r.version + 1 });
    return { status: 200, body: structuredClone(r) };
  };
  const invalid = () => problem(409, "INVALID_STATE", `the run is ${r.status}`);
  switch (s) {
    case "approve":
    case "reject": {
      if (!has(me, "finance.approve")) return problem(403, "FORBIDDEN", "needs finance.approve");
      if (r.status !== "awaiting_approval") return invalid();
      if (r.proposed_by === me.user_id)
        return problem(403, "SELF_APPROVAL", "you proposed this run: someone else decides it");
      if (s === "reject" && !comment)
        return problem(422, "VALIDATION_FAILED", "say why", [
          { field: "comment", message: "required to send back" },
        ]);
      return s === "approve"
        ? bump({
            status: "approved",
            approved_by: me.user_id,
            approved_by_name: me.display_name,
            approved_at: now,
            decision_comment: comment,
          })
        : bump({ status: "rejected", decision_comment: comment });
    }
    case "cancel": {
      if (!has(me, "finance.manage")) return problem(403, "FORBIDDEN", "needs finance.manage");
      if (r.status !== "awaiting_approval" && r.status !== "approved") return invalid();
      if (!comment)
        return problem(422, "VALIDATION_FAILED", "say why", [
          { field: "comment", message: "required to cancel" },
        ]);
      return bump({
        status: "cancelled",
        cancelled_by_name: me.display_name,
        cancelled_at: now,
        cancel_reason: comment,
      });
    }
    case "pay": {
      if (!has(me, "finance.manage")) return problem(403, "FORBIDDEN", "needs finance.manage");
      if (r.status === "awaiting_approval")
        return problem(409, "RUN_NEEDS_APPROVAL", "the director approves the run first");
      if (r.status !== "approved") return invalid();
      if (r.approved_by === me.user_id)
        return problem(403, "SELF_APPROVAL", "you approved this run: someone else pays it");
      const refs = body.references ?? [];
      const fields: FieldErr[] = [];
      refs.forEach((x, i) => {
        if (!r.suppliers.some((s) => s.supplier_id === x.supplier_id))
          fields.push({ field: `references[${i}].supplier_id`, message: "not on this run" });
        const t = x.reference.trim();
        if (t.length < 1 || t.length > 100)
          fields.push({ field: `references[${i}].reference`, message: "1-100 characters" });
      });
      if (fields.length) return problem(422, "VALIDATION_FAILED", "check the references", fields);
      const owed = new Map(owedMockBills().map((b) => [b.id, b]));
      const stale = r.suppliers.some((s) =>
        s.bills.some((b) => cents(owed.get(b.bill_id)?.balance_due ?? "0") < cents(b.amount)),
      );
      if (stale) return problem(409, "RUN_BALANCE_CHANGED", "a bill no longer owes that much");
      const money = MONEY_ACCOUNT[r.journal_code] ?? "1020";
      for (const s of r.suppliers) {
        const e = postMockEntry({
          date: r.pay_date,
          journal: r.journal_code,
          branch: { id: branches.main.id, name: branches.main.name },
          source: "supplier_payment",
          sourceId: nextId(),
          by: me,
          lines: [
            {
              account_code: "2100",
              side: "debit",
              amount: s.amount,
              supplier: { id: s.supplier_id, name: s.supplier_name },
              text: `Payment run ${r.code}`,
            },
            { account_code: money, side: "credit", amount: s.amount },
          ],
        });
        s.entry_id = e.id;
        s.entry_code = e.code;
        s.reference = refs.find((x) => x.supplier_id === s.supplier_id)?.reference.trim() ?? null;
        for (const b of s.bills) {
          settleMockBill(b.bill_id, b.amount);
          b.balance_due = text(cents(b.balance_due) - cents(b.amount));
        }
      }
      return bump({ status: "paid", paid_by_name: me.display_name, paid_at: now });
    }
    default:
      return problem(404, "NOT_FOUND", "no such step");
  }
}

// ---- payables reads ----

type Band = "not_due" | "days_1_30" | "days_31_60" | "days_61_90" | "over_90";

function band(due: string, asOf: string): Band {
  const days = Math.round((Date.parse(asOf) - Date.parse(due)) / 86_400_000);
  if (days <= 0) return "not_due";
  if (days <= 30) return "days_1_30";
  if (days <= 60) return "days_31_60";
  if (days <= 90) return "days_61_90";
  return "over_90";
}

function ageing(asOf: string): Schemas["SupplierAgeingRowDto"][] {
  const rows = new Map<string, Schemas["SupplierAgeingRowDto"]>();
  for (const b of owedMockBills()) {
    if (b.bill_date > asOf) continue;
    const r = rows.get(b.supplier_id) ?? {
      supplier_id: b.supplier_id,
      supplier_code: b.supplier_code,
      supplier_name: b.supplier_name,
      not_due: "0.00",
      days_1_30: "0.00",
      days_31_60: "0.00",
      days_61_90: "0.00",
      over_90: "0.00",
      unallocated: "0.00",
      balance: "0.00",
    };
    const k = band(b.due_date, asOf);
    const owed = cents(b.balance_due ?? "0");
    r[k] = text(cents(r[k]) + owed);
    r.balance = text(cents(r.balance) + owed);
    rows.set(b.supplier_id, r);
  }
  return [...rows.values()].sort((a, b) => a.supplier_name.localeCompare(b.supplier_name));
}

function openItems(supplierId: string): Schemas["SupplierOpenItemDto"][] {
  return owedMockBills()
    .filter((b) => b.supplier_id === supplierId)
    .sort((a, b) => a.bill_date.localeCompare(b.bill_date))
    .map((b) => ({
      entry_id: b.entry_id!,
      entry_code: b.entry_code ?? "",
      entry_date: b.bill_date,
      due_date: b.due_date,
      kind: "bill",
      reference: b.code ?? null,
      supplier_invoice: b.supplier_invoice,
      amount: b.total,
      balance_due: b.balance_due ?? b.total,
    }));
}

/** My Tasks: runs sent to the director, as the API lists them (organization-wide). */
export function runTaskSources(): TaskSource[] {
  return state.runs.map((r) => ({
    task: {
      type: "payment_run" as const,
      document_id: r.id,
      number: Number(r.code.slice(-5)),
      title: r.code,
      collection: null,
      agreement_id: null,
      agreement_new: false,
      line_no: null,
      requested_by: r.proposed_by_name,
      requested_at: r.proposed_at,
      branch: null,
      stake: [
        { kind: "total" as const, amount: r.total },
        { kind: "party" as const, name: `${r.journal_name}, paying ${r.pay_date}` },
        { kind: "lines" as const, count: r.suppliers.length },
      ],
    },
    waiting: r.status === "awaiting_approval",
    makers: [r.proposed_by],
    permission: "finance.approve",
    checkedAt: null,
    decidedBy: r.approved_by ?? null,
    decision: r.approved_by ? ("approved" as const) : null,
    decidedAt: r.approved_at ?? null,
  }));
}

export const financeRunsHandlers = [
  http.get("*/api/v1/finance/payment-runs/payable-bills", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "needs finance.manage");
    const dueBy = new URL(request.url).searchParams.get("due_by");
    if (dueBy && !DATE.test(dueBy))
      return err(422, "VALIDATION_FAILED", "check the date", [
        { field: "due_by", message: "YYYY-MM-DD" },
      ]);
    return HttpResponse.json(payable(dueBy).map(payableDto));
  }),

  http.get("*/api/v1/finance/payment-runs", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
    const status = new URL(request.url).searchParams.get("status");
    const items = state.runs
      .filter((r) => !status || r.status === status)
      .sort((a, b) => b.proposed_at.localeCompare(a.proposed_at))
      .map(summary);
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/finance/payment-runs", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    const body = (await request.json()) as Schemas["CreateRunRequest"];
    return idempotent(request.headers.get("Idempotency-Key"), () => propose(me, body));
  }),

  http.get(
    "*/api/v1/finance/payment-runs/:runId/suppliers/:supplierId/remittance",
    ({ request, params }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "sign in");
      if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
      const r = state.runs.find((x) => x.id === params.runId);
      const s = r?.suppliers.find((x) => x.supplier_id === params.supplierId);
      if (!r || !s) return err(404, "NOT_FOUND", "no such run or supplier");
      if (r.status !== "paid") return err(409, "RUN_NOT_PAID", "the run is not paid");
      // A tiny stand-in PDF: the real one comes from the API.
      return new HttpResponse(`%PDF-1.7\n% Remittance ${r.code} ${s.supplier_code}\n%%EOF\n`, {
        headers: {
          "Content-Type": "application/pdf",
          "Content-Disposition": `attachment; filename="remittance-${r.code}-${s.supplier_code}.pdf"`,
        },
      });
    },
  ),

  http.get("*/api/v1/finance/payment-runs/:runId", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
    const r = state.runs.find((x) => x.id === params.runId);
    return r ? HttpResponse.json(r) : err(404, "NOT_FOUND", "no such run");
  }),

  http.post("*/api/v1/finance/payment-runs/:runId/:step", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    const r = state.runs.find((x) => x.id === params.runId);
    if (!r) return err(404, "NOT_FOUND", "no such run");
    const body = (await request.json()) as Schemas["RunStepRequest"];
    return idempotent(request.headers.get("Idempotency-Key"), () =>
      step(me, r, String(params.step), body),
    );
  }),

  http.get("*/api/v1/finance/payables/ageing", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
    const asOf = new URL(request.url).searchParams.get("as_of") || today();
    if (!DATE.test(asOf))
      return err(422, "VALIDATION_FAILED", "check the date", [
        { field: "as_of", message: "YYYY-MM-DD" },
      ]);
    return HttpResponse.json({ as_of: asOf, rows: ageing(asOf) });
  }),

  http.get(
    "*/api/v1/finance/payables/suppliers/:supplierId/statement-check",
    ({ request, params }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "sign in");
      if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
      const supplierId = String(params.supplierId);
      const raw = new URL(request.url).searchParams.get("statement_balance")?.trim() ?? "";
      if (raw && !/^-?\d{1,12}(\.\d{1,2})?$/.test(raw))
        return err(422, "VALIDATION_FAILED", "check the amount", [
          { field: "statement_balance", message: "an amount such as 12500.00" },
        ]);
      const items = openItems(supplierId);
      const any = owedMockBills().find((b) => b.supplier_id === supplierId);
      const ours = items.reduce((t, i) => t + cents(i.balance_due), 0n);
      const stated = raw ? (raw.startsWith("-") ? -cents(raw.slice(1)) : cents(raw)) : null;
      return HttpResponse.json({
        supplier_id: supplierId,
        supplier_code: any?.supplier_code ?? "",
        supplier_name: any?.supplier_name ?? "",
        our_balance: text(ours),
        statement_balance: stated == null ? null : text(stated),
        difference: stated == null ? null : text(stated - ours),
        items,
      });
    },
  ),
];
