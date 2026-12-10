//! Mock credit notes (plan `finance` phase 7.8; design F4; gate Q2): raised by finance for any
//! reason, or by a sales supervisor for damage or a short delivery at their site; submitted by
//! their maker; approved (posting it) or sent back by the director, never the maker; cancelled
//! before posting. Approval settles the invoice's balance first and keeps the rest on account.
//! Over-crediting a line is refused. Seeded: one awaiting the director's approval.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import {
  applyCredit,
  err,
  mockInvoice,
  raisesAt,
  readsFinance,
  seededCreditInvoice,
} from "./financeInvoices";
import { personas } from "./personas";
import type { TaskSource } from "./taskSource";

type Note = Schemas["CreditNoteDto"];
type Reason = Schemas["CreditReasonDto"];
type LineIn = Schemas["CreditNoteLineRequest"];
type Invoice = Schemas["InvoiceDto"];

interface State {
  notes: Note[];
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
  number: number;
}

let state: State;

const toCents = (v: string) => Math.round(Number(v) * 100);
const money = (c: number) => (c / 100).toFixed(2);
const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;

function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-00000072${state.seq.toString(16).padStart(4, "0")}`;
}

/** Units or amounts already credited on each line of an invoice by live notes. */
function credited(invoiceId: string, except: string | null) {
  const units = new Map<number, number>();
  const net = new Map<number, number>();
  for (const n of state.notes) {
    if (n.invoice_id !== invoiceId || n.id === except || n.status === "cancelled") continue;
    for (const l of n.lines) {
      units.set(l.invoice_line_no, (units.get(l.invoice_line_no) ?? 0) + l.quantity);
      net.set(l.invoice_line_no, (net.get(l.invoice_line_no) ?? 0) + toCents(l.net));
    }
  }
  return { units, net };
}

type Built = { ok: true; lines: Note["lines"] } | { ok: false; status: number; body: unknown };

function build(inv: Invoice, reason: Reason, lines: LineIn[], except: string | null): Built {
  const fields: Array<{ field: string; message: string }> = [];
  const done = credited(inv.id, except);
  const out: Note["lines"] = [];
  lines.forEach((l, i) => {
    const il = inv.lines.find((x) => x.line_no === l.invoice_line_no);
    if (!il)
      return fields.push({
        field: `lines[${i}].invoice_line_no`,
        message: "is not on the invoice",
      });
    const rate = Number(il.tax_rate ?? "0") / 100;
    let net: number;
    let quantity = 0;
    if (reason === "price_correction") {
      net = toCents(l.net ?? "0");
      if (!(net > 0)) return fields.push({ field: `lines[${i}].net`, message: "must be above 0" });
      if (net + (done.net.get(il.line_no) ?? 0) > toCents(il.net))
        return fields.push({ field: "", message: "CREDIT_EXCEEDS_INVOICE" });
    } else {
      quantity = l.quantity ?? 0;
      if (!(quantity > 0))
        return fields.push({ field: `lines[${i}].quantity`, message: "must be above 0" });
      if (quantity + (done.units.get(il.line_no) ?? 0) > il.quantity)
        return fields.push({ field: "", message: "CREDIT_EXCEEDS_INVOICE" });
      net = toCents(il.unit_price) * quantity;
    }
    const vat = Math.round(net * rate);
    out.push({
      line_no: out.length + 1,
      invoice_line_no: il.line_no,
      product_name: il.product_name,
      unit_code: il.unit_code,
      quantity,
      net: money(net),
      vat: money(vat),
      gross: money(net + vat),
      tax_code: il.tax_code,
      tax_rate: il.tax_rate,
    });
  });
  if (fields.some((f) => f.message === "CREDIT_EXCEEDS_INVOICE"))
    return {
      ok: false,
      status: 409,
      body: body("CREDIT_EXCEEDS_INVOICE", "that is more than is left to credit on the line"),
    };
  if (lines.length === 0) fields.push({ field: "lines", message: "needs 1 to 500 lines" });
  if (fields.length)
    return {
      ok: false,
      status: 422,
      body: body("VALIDATION_FAILED", "request validation failed", fields),
    };
  return { ok: true, lines: out };
}

function body(
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
  return { code, message, request_id: "mock-credit-notes", details: { fields } };
}

function sum(lines: Note["lines"]) {
  const c = (k: "net" | "vat" | "gross") => money(lines.reduce((n, l) => n + toCents(l[k]), 0));
  return { net: c("net"), vat: c("vat"), gross: c("gross") };
}

/** After the invoices: the seed credits Coast Care's issued invoice. */
export function resetFinanceCreditNotes(): void {
  state = { notes: [], keys: new Map(), seq: 0, number: 0 };
  const inv = mockInvoice(seededCreditInvoice())!;
  const finance = meOf("finance");
  const built = build(inv, "damage", [{ invoice_line_no: 1, quantity: 1 }], null);
  if (!built.ok) return;
  state.notes.push({
    id: nextId(),
    status: "awaiting_approval",
    code: null,
    invoice_id: inv.id,
    invoice_code: inv.code,
    customer_id: inv.customer_id,
    customer_name: inv.customer_name,
    site_id: inv.site_id,
    site_name: inv.site_name,
    reason: "damage",
    note: "One box crushed in transit",
    ...sum(built.lines),
    created_by: finance.user_id,
    created_by_name: finance.display_name,
    created_at: new Date(Date.now() - 3_600_000).toISOString(),
    submitted_at: new Date(Date.now() - 3_000_000).toISOString(),
    decided_by: null,
    decided_by_name: null,
    decided_at: null,
    decision_comment: null,
    credit_date: null,
    entry_id: null,
    entry_code: null,
    applied: null,
    on_account: null,
    cancel_reason: null,
    version: 2,
    lines: built.lines,
  });
}

resetFinanceCreditNotes();

export function creditNoteTaskSources(): TaskSource[] {
  return state.notes.map((n) => ({
    task: {
      type: "credit_note" as const,
      document_id: n.id,
      number: null,
      title: `Credit note on ${n.invoice_code ?? "an invoice"}`,
      collection: null,
      agreement_id: null,
      agreement_new: false,
      line_no: null,
      requested_by: n.created_by_name,
      requested_at: n.submitted_at ?? n.created_at,
      branch: { id: n.site_id, name: n.site_name },
      stake: [
        { kind: "total" as const, amount: n.gross },
        { kind: "party" as const, name: n.customer_name },
      ],
    },
    waiting: n.status === "awaiting_approval",
    makers: [n.created_by],
    permission: "finance.approve",
    checkedAt: null,
    decidedBy: n.decided_by ?? null,
    decision:
      n.status === "posted"
        ? ("approved" as const)
        : n.status === "sent_back"
          ? ("rejected" as const)
          : null,
    decidedAt: n.decided_at ?? null,
  }));
}

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const has = (me: Me, p: string) => me.organization_permissions.includes(p);
const sees = (me: Me, n: { site_id: string }) => readsFinance(me) || raisesAt(me, n.site_id);

function mayRaise(me: Me, reason: Reason, site: string): boolean {
  if (has(me, "finance.manage")) return true;
  return raisesAt(me, site) && reason !== "price_correction";
}

function idempotent(key: string | null, run: () => { status: number; body: unknown }) {
  if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
  const prior = state.keys.get(key);
  const res = prior ?? run();
  if (!prior && res.status < 500) state.keys.set(key, res);
  return HttpResponse.json(res.body as object, { status: res.status });
}

const BASE = "*/api/v1/finance/credit-notes";

export const financeCreditNoteHandlers = [
  http.get(BASE, ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const raiser = me.branches.some((b) => b.permissions.includes("finance.credit_note.raise"));
    if (!readsFinance(me) && !raiser) return err(403, "FORBIDDEN", "finance.read is required");
    const q = new URL(request.url).searchParams;
    const status = q.get("status");
    const invoice = q.get("invoice_id");
    const customer = q.get("customer_id");
    const items = state.notes
      .filter(
        (n) =>
          sees(me, n) &&
          (!status || n.status === status) &&
          (!invoice || n.invoice_id === invoice) &&
          (!customer || n.customer_id === customer),
      )
      .sort((a, b) => b.created_at.localeCompare(a.created_at))
      .map((n) => ({ ...n, lines: [] }));
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post(BASE, async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const input = (await request.json()) as {
      invoice_id: string;
      reason: Reason;
      note: string;
      lines: LineIn[];
    };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const inv = mockInvoice(input.invoice_id);
      if (!inv) return { status: 404, body: body("NOT_FOUND", "no such invoice") };
      if (!mayRaise(me, input.reason, inv.site_id))
        return { status: 403, body: body("FORBIDDEN", "no raising right here for that reason") };
      if (inv.status !== "issued")
        return { status: 409, body: body("INVALID_STATE", "only an issued invoice is credited") };
      if (!input.note?.trim())
        return {
          status: 422,
          body: body("VALIDATION_FAILED", "request validation failed", [
            { field: "note", message: "is required" },
          ]),
        };
      const built = build(inv, input.reason, input.lines, null);
      if (!built.ok) return built;
      const n: Note = {
        id: nextId(),
        status: "draft",
        code: null,
        invoice_id: inv.id,
        invoice_code: inv.code,
        customer_id: inv.customer_id,
        customer_name: inv.customer_name,
        site_id: inv.site_id,
        site_name: inv.site_name,
        reason: input.reason,
        note: input.note.trim(),
        ...sum(built.lines),
        created_by: me.user_id,
        created_by_name: me.display_name,
        created_at: new Date().toISOString(),
        submitted_at: null,
        decided_by: null,
        decided_by_name: null,
        decided_at: null,
        decision_comment: null,
        credit_date: null,
        entry_id: null,
        entry_code: null,
        applied: null,
        on_account: null,
        cancel_reason: null,
        version: 1,
        lines: built.lines,
      };
      state.notes.push(n);
      return { status: 201, body: n };
    });
  }),

  http.get(`${BASE}/:id`, ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const n = state.notes.find((x) => x.id === params.id);
    if (!n || !sees(me, n)) return err(404, "NOT_FOUND", "no such credit note");
    return HttpResponse.json(n);
  }),

  http.patch(`${BASE}/:id`, async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const n = state.notes.find((x) => x.id === params.id);
    if (!n || !sees(me, n)) return err(404, "NOT_FOUND", "no such credit note");
    const input = (await request.json()) as {
      expected_version: number;
      reason: Reason;
      note: string;
      lines: LineIn[];
    };
    if (n.created_by !== me.user_id)
      return err(403, "FORBIDDEN", "only the person who raised the credit note changes it");
    if (n.status !== "draft" && n.status !== "sent_back")
      return err(409, "INVALID_STATE", "only a draft or sent-back note is edited");
    if (n.version !== input.expected_version) return err(409, "VERSION_CONFLICT", "it changed");
    if (!mayRaise(me, input.reason, n.site_id)) return err(403, "FORBIDDEN", "not for that reason");
    const built = build(mockInvoice(n.invoice_id)!, input.reason, input.lines, n.id);
    if (!built.ok) return HttpResponse.json(built.body as object, { status: built.status });
    Object.assign(n, {
      reason: input.reason,
      note: input.note.trim(),
      lines: built.lines,
      ...sum(built.lines),
      version: n.version + 1,
    });
    return HttpResponse.json(n);
  }),

  http.post(`${BASE}/:id/:step`, async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const input = (await request.json()) as { expected_version: number; comment?: string | null };
    const step = String(params.step);
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const n = state.notes.find((x) => x.id === params.id);
      if (!n || !sees(me, n))
        return { status: 404, body: body("NOT_FOUND", "no such credit note") };
      if (n.version !== input.expected_version)
        return { status: 409, body: body("VERSION_CONFLICT", "it changed") };
      const comment = (input.comment ?? "").trim();
      const at = new Date().toISOString();
      const maker = n.created_by === me.user_id;
      const state409 = {
        status: 409,
        body: body("INVALID_STATE", `a ${n.status} note can't be ${step}`),
      };
      switch (step) {
        case "submit":
          if (!maker) return { status: 403, body: body("FORBIDDEN", "only its maker submits it") };
          if (n.status !== "draft" && n.status !== "sent_back") return state409;
          n.status = "awaiting_approval";
          n.submitted_at = at;
          break;
        case "approve":
        case "send_back": {
          if (!has(me, "finance.approve"))
            return { status: 403, body: body("FORBIDDEN", "finance.approve is required") };
          if (maker)
            return { status: 403, body: body("SELF_APPROVAL", "you raised this credit note") };
          if (n.status !== "awaiting_approval") return state409;
          if (step === "send_back" && !comment)
            return {
              status: 422,
              body: body("VALIDATION_FAILED", "request validation failed", [
                { field: "comment", message: "is required to send back" },
              ]),
            };
          n.decided_by = me.user_id;
          n.decided_by_name = me.display_name;
          n.decided_at = at;
          n.decision_comment = comment || null;
          if (step === "approve") {
            state.number += 1;
            n.status = "posted";
            n.code = `CN-${String(state.number).padStart(5, "0")}`;
            n.credit_date = at.slice(0, 10);
            n.entry_id = nextId();
            n.entry_code = `SJ-9${String(state.number).padStart(4, "0")}`;
            Object.assign(n, applyCredit(n.invoice_id, toCents(n.gross)));
          } else n.status = "sent_back";
          break;
        }
        case "cancel":
          if (!maker && !has(me, "finance.manage"))
            return { status: 403, body: body("FORBIDDEN", "only its maker or finance cancels it") };
          if (n.status === "posted" || n.status === "cancelled") return state409;
          if (!comment)
            return {
              status: 422,
              body: body("VALIDATION_FAILED", "request validation failed", [
                { field: "comment", message: "is required to cancel" },
              ]),
            };
          n.status = "cancelled";
          n.cancel_reason = comment;
          break;
        default:
          return { status: 404, body: body("NOT_FOUND", "no such step") };
      }
      n.version += 1;
      return { status: 200, body: n };
    });
  }),
];
