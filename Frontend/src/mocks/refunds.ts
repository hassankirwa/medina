//! Refunds in the mock (finance F6): two customers with money on account at the main branch,
//! their saved numbers, and refunds asked for, prepared and sent. The steps and who may take
//! them follow the API. Every value is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomers } from "./customers";
import { mockDay } from "./dailyClose";
import { mockJournals } from "./finance";
import { moneyOf } from "./paymentChecker";
import { branches, personas } from "./personas";
import type { TaskSource } from "./taskSource";

type Refund = Schemas["RefundDto"];
type Account = Schemas["RefundAccountDto"];
type Credit = Schemas["CustomerCreditDto"];

const LIMIT = "2000.00";
const OPEN = ["requested", "prepared", "approved"];

const cents = (s: string | null | undefined) => Math.round(Number(s ?? 0) * 100);
const text = (c: number) => (c / 100).toFixed(2);
const uid = (n: number) => `6f000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const now = () => new Date().toISOString();

const CLERK = uid(601);
const FINANCE = "00000000-0000-4000-8000-0000000000ab";

/** The money on account: never on a customer whose money other screens' tests read. */
interface Source {
  customer: string;
  credit: Credit;
}

let refunds: Refund[] | null = null;
let accounts: Account[] = [];
let sources: Source[] = [];
let decided: Record<string, { by: string; decision: "approved" | "rejected"; at: string }> = {};
let seq = 0;

export function resetRefunds(): void {
  refunds = null;
  accounts = [];
  sources = [];
  decided = {};
  seq = 0;
}

/** The customers seeded here: the second (owes) and third (owes nothing). */
export function refundCustomers() {
  const [, owing, clear] = mockCustomers();
  return { owing: owing!, clear: clear! };
}

function credit(document: string, method: string, open: string, extra?: Partial<Credit>): Credit {
  return {
    line_id: uid(++seq),
    payment_id: uid(++seq),
    document,
    date: mockDay(6),
    method,
    branch_id: branches.main.id,
    branch_name: branches.main.name,
    recorded_by_id: CLERK,
    open,
    held: "0.00",
    refunding: "0.00",
    confirmation: "receipt",
    checked_by_name: null,
    ...extra,
  };
}

function account(customer: string, number: string, holder: string, checked: boolean): Account {
  return {
    id: uid(++seq),
    customer_id: customer,
    kind: "mpesa",
    number,
    bank_name: null,
    holder_name: holder,
    contact_name: null,
    added_by_id: CLERK,
    added_by_name: "Synthetic Clerk",
    added_at: `${mockDay(5)}T08:00:00Z`,
    checked_by_name: checked ? "Synthetic Accountant" : null,
    checked_at: checked ? `${mockDay(5)}T10:00:00Z` : null,
    check_note: checked ? "Called the owner" : null,
    retired_at: null,
    retire_reason: null,
    version: checked ? 2 : 1,
  };
}

function build(s: Source, amount: string, by: { id: string; name: string }): Refund {
  const c = mockCustomers().find((x) => x.id === s.customer)!;
  const n = (refunds?.length ?? 0) + 1;
  return {
    id: uid(++seq),
    code: `RFD-2026-${String(n).padStart(5, "0")}`,
    customer_id: c.id,
    customer_code: c.code,
    customer_name: c.name,
    source_document: s.credit.document,
    source_date: s.credit.date,
    source_method: s.credit.method,
    source_reference: null,
    payment_id: s.credit.payment_id,
    branch_id: s.credit.branch_id!,
    branch_name: s.credit.branch_name!,
    amount,
    method: "mpesa",
    account: null,
    reason: "Paid twice",
    method_reason: null,
    unpaid_reason: null,
    unpaid_now: text(unpaid(c.id).reduce((t, i) => t + cents(i.balance_due), 0)),
    small_cash: false,
    status: "requested",
    requested_by_id: by.id,
    requested_by_name: by.name,
    requested_at: now(),
    prepared_by_id: null,
    prepared_by_name: null,
    prepared_at: null,
    prepare_note: null,
    journal_id: null,
    journal_name: null,
    approved_by_name: null,
    approved_at: null,
    approval_note: null,
    paid_by_name: null,
    paid_at: null,
    paid_on: null,
    reference: null,
    received_by: null,
    charge: "0.00",
    entry_id: null,
    closed_by_name: null,
    closed_at: null,
    close_reason: null,
    returned_by_name: null,
    returned_at: null,
    return_reason: null,
    reversal_entry_id: null,
    line: null,
    suggestions: [],
    version: 1,
  };
}

/** Sets the seed up on first use: the customers' mock seeds itself lazily too. */
function all(): Refund[] {
  if (refunds) return refunds;
  const { owing, clear } = refundCustomers();
  sources = [
    { customer: clear.id, credit: credit("RCP-2026-00901", "mpesa", "5000.00") },
    {
      customer: clear.id,
      credit: credit("RCP-2026-00902", "mpesa", "700.00", { confirmation: "waiting" }),
    },
    {
      customer: clear.id,
      credit: credit("RCP-2026-00903", "mpesa", "900.00", { held: "900.00" }),
    },
    { customer: owing.id, credit: credit("RCP-2026-00904", "cash", "3000.00") },
  ];
  for (const s of sources) moneyOf(s.customer).credits.push(s.credit);
  const number = account(clear.id, "+254700000321", "Synthetic Owner", true);
  accounts = [number, account(clear.id, "+254700000322", "Synthetic Partner", false)];
  refunds = [];
  const clerk = { id: CLERK, name: "Synthetic Clerk" };
  const seeded = (amount: string, by: typeof clerk, more: Partial<Refund>) => {
    const r = { ...build(sources[0]!, amount, by), account: number, ...more };
    refunds!.push(r);
    if (OPEN.includes(r.status)) hold(r, 1);
  };
  seeded("1000.00", clerk, { requested_at: `${mockDay(1)}T08:00:00Z` });
  seeded("600.00", clerk, {
    status: "prepared",
    prepared_by_id: FINANCE,
    prepared_by_name: "Joyce Otieno",
    prepared_at: `${mockDay(1)}T10:00:00Z`,
    journal_name: "M-Pesa till: Main",
    requested_at: `${mockDay(2)}T08:00:00Z`,
    version: 2,
  });
  seeded("250.00", clerk, {
    status: "paid",
    approved_by_name: "Grace Wanjiku",
    approved_at: `${mockDay(3)}T09:00:00Z`,
    paid_by_name: "Joyce Otieno",
    paid_at: `${mockDay(3)}T11:00:00Z`,
    paid_on: mockDay(3),
    reference: "SYN0REFUND1",
    requested_at: `${mockDay(4)}T08:00:00Z`,
    suggestions: [
      {
        line_id: uid(801),
        line_version: 1,
        date: mockDay(3),
        reference: "SYNOUT001",
        details: "PAID OUT",
        amount: "-250.00",
      },
    ],
    version: 4,
  });
  return refunds;
}

const sourceOf = (r: Refund) => sources.find((s) => s.credit.payment_id === r.payment_id);

/** Sets a refund's money aside (1) or lets it go (-1). */
function hold(r: Refund, way: 1 | -1) {
  const c = sourceOf(r)?.credit;
  if (!c) return;
  c.held = text(cents(c.held) + way * cents(r.amount));
  c.refunding = text(cents(c.refunding) + way * cents(r.amount));
}

function unpaid(customer: string): Schemas["OverdueItemDto"][] {
  return customer === refundCustomers().owing.id
    ? [
        {
          line_id: uid(701),
          invoice_id: null,
          document: "INV-2026-00077",
          due_date: mockDay(20),
          balance_due: "1200.00",
        },
      ]
    : [];
}

function fail(status: number, code: string, message: string, fields?: Record<string, string>) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-refunds",
      details: fields
        ? { fields: Object.entries(fields).map(([field, m]) => ({ field, message: m })) }
        : {},
    },
    { status },
  );
}

const invalid = (fields: Record<string, string>) =>
  fail(422, "VALIDATION_FAILED", "check the fields", fields);
const forbidden = () => fail(403, "FORBIDDEN", "Your roles don't allow this.");

function persona(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace("Bearer mock:", "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const org = (me: Me, perm: string) => me.organization_permissions.includes(perm);
const at = (me: Me, perm: string, branch?: string | null) =>
  me.branches.some((b) => (!branch || b.branch.id === branch) && b.permissions.includes(perm));
const everywhere = (me: Me) =>
  ["finance.read", "finance.manage", "finance.approve"].some((p) => org(me, p));
const sees = (me: Me, r: Refund) =>
  everywhere(me) || me.branches.some((b) => b.branch.id === r.branch_id);

const refundable = (c: Credit) =>
  c.confirmation === "waiting" ? 0 : Math.max(0, cents(c.open) - cents(c.held));
const preferred = (m: string | null | undefined): Schemas["RefundMethodDto"] | null =>
  m === "mpesa" || m === "cash" ? m : m ? "bank" : null;

export function refundTaskSources(): TaskSource[] {
  return all().map((r) => {
    const small = r.small_cash && !r.prepared_by_id;
    const cash = r.method === "cash";
    const [stage, permission, branch] =
      r.status === "prepared"
        ? ["approve", "finance.approve", null]
        : r.status === "approved"
          ? cash
            ? ["hand_over", "finance.counter", r.branch_id]
            : ["send", "finance.manage", null]
          : small
            ? ["small_cash", "finance.refund.approve_cash", r.branch_id]
            : ["prepare", "finance.manage", null];
    const d = decided[r.id];
    return {
      task: {
        type: "refund" as const,
        document_id: r.id,
        number: null,
        title: r.code,
        collection: stage,
        agreement_id: null,
        agreement_new: false,
        line_no: null,
        requested_by: r.requested_by_name,
        requested_at: r.requested_at,
        branch: { id: r.branch_id, name: r.branch_name },
        stake: [
          { kind: "total" as const, amount: r.amount },
          { kind: "party" as const, name: r.customer_name },
        ],
      },
      waiting: OPEN.includes(r.status),
      makers:
        stage === "approve" || stage === "small_cash"
          ? [r.requested_by_id, r.prepared_by_id].filter((x): x is string => !!x)
          : [],
      permission,
      checkedAt: branch,
      decidedBy: d?.by ?? null,
      decision: d?.decision ?? null,
      decidedAt: d?.at ?? null,
    } satisfies TaskSource;
  });
}

function ask(me: Me, b: Schemas["CreateRefundRequest"]) {
  const c = moneyOf(b.customer_id).credits.find((x) => x.line_id === b.source_line_id);
  if (!c) return invalid({ source_line_id: "has no money left on account to refund" });
  if (!at(me, "finance.refund.request", c.branch_id)) return forbidden();
  const amount = cents(b.amount);
  if (!/^\d+(\.\d{1,2})?$/.test(b.amount) || amount === 0)
    return invalid({ amount: "must be an amount more than zero" });
  if (c.confirmation === "waiting") return fail(409, "NOT_CONFIRMED", "not confirmed");
  if (amount > refundable(c))
    return amount <= cents(c.open)
      ? fail(409, "BALANCE_HELD", "held")
      : fail(409, "NOT_REFUNDABLE", "too much");
  const account = accounts.find((a) => a.id === b.refund_account_id) ?? null;
  const missing: Record<string, string> = {};
  if (b.method !== "cash" && !account) missing.refund_account_id = "choose the customer's number";
  if (preferred(c.method) !== b.method && !b.method_reason)
    missing.method_reason = "say why it is not sent back the way they paid";
  if (unpaid(b.customer_id).length && !b.unpaid_reason)
    missing.unpaid_reason = "use the money there, or say why it is refunded";
  if (Object.keys(missing).length) return invalid(missing);
  const r: Refund = {
    ...build({ customer: b.customer_id, credit: c }, text(amount), {
      id: me.user_id,
      name: me.display_name,
    }),
    method: b.method,
    account,
    reason: b.reason,
    method_reason: b.method_reason ?? null,
    unpaid_reason: b.unpaid_reason ?? null,
    small_cash: b.method === "cash" && amount <= cents(LIMIT),
  };
  if (!sourceOf(r)) sources.push({ customer: b.customer_id, credit: c });
  all().unshift(r);
  hold(r, 1);
  return HttpResponse.json(r, { status: 201 });
}

type Body = Partial<
  Schemas["PrepareRefundRequest"] &
    Schemas["SendRefundRequest"] &
    Schemas["RefundReasonRequest"] &
    Schemas["MatchRefundLineRequest"]
>;

function step(me: Me, r: Refund, name: string, b: Body) {
  const manage = org(me, "finance.manage");
  const small = r.small_cash && !r.prepared_by_id;
  const smallHere = small && at(me, "finance.refund.approve_cash", r.branch_id);
  const wrong = () => fail(409, "INVALID_STATE", "changed");
  const close = (status: Refund["status"]) => {
    if (!OPEN.includes(r.status)) return wrong();
    if (!b.reason?.trim()) return invalid({ reason: "say why" });
    hold(r, -1);
    r.status = status;
    r.closed_by_name = me.display_name;
    r.closed_at = now();
    r.close_reason = b.reason;
    return null;
  };
  switch (name) {
    case "prepare": {
      if (!manage) return forbidden();
      if (r.status !== "requested") return wrong();
      const a = accounts.find((x) => x.id === (b.refund_account_id ?? r.account?.id)) ?? null;
      if (r.method !== "cash" && !a?.checked_at) return fail(409, "ACCOUNT_NOT_CHECKED", "check");
      const j =
        mockJournals().find((x) => x.id === b.journal_id) ??
        mockJournals().find((x) => x.kind === r.method);
      Object.assign(r, {
        status: "prepared",
        account: a,
        journal_id: j?.id ?? null,
        journal_name: j?.name ?? null,
        prepared_by_id: me.user_id,
        prepared_by_name: me.display_name,
        prepared_at: now(),
        prepare_note: b.note ?? null,
      } satisfies Partial<Refund>);
      return null;
    }
    case "approve":
      if (small ? !smallHere : !org(me, "finance.approve")) return forbidden();
      if (r.requested_by_id === me.user_id || r.prepared_by_id === me.user_id)
        return fail(409, "SELF_APPROVAL", "someone else");
      if (r.status !== (small ? "requested" : "prepared")) return wrong();
      r.status = "approved";
      r.approved_by_name = me.display_name;
      r.approved_at = now();
      r.approval_note = b.note ?? null;
      decided[r.id] = { by: me.user_id, decision: "approved", at: now() };
      return null;
    case "reject":
      if (!manage && !org(me, "finance.approve") && !smallHere) return forbidden();
      decided[r.id] = { by: me.user_id, decision: "rejected", at: now() };
      return close("rejected");
    case "withdraw":
      return r.requested_by_id === me.user_id ? close("withdrawn") : forbidden();
    case "send": {
      const cash = r.method === "cash";
      if (cash ? !at(me, "finance.counter", r.branch_id) : !manage) return forbidden();
      if (r.status !== "approved") return wrong();
      if (cash && !b.received_by) return invalid({ received_by: "say who took it" });
      if (!cash && !b.reference) return invalid({ reference: "is required" });
      if (all().some((x) => x.reference && x.reference === b.reference && x.status === "paid"))
        return fail(409, "REFERENCE_USED", "used");
      hold(r, -1);
      const c = sourceOf(r)?.credit;
      if (c) c.open = text(cents(c.open) - cents(r.amount));
      Object.assign(r, {
        status: "paid",
        paid_by_name: me.display_name,
        paid_at: now(),
        paid_on: b.day ?? mockDay(),
        reference: b.reference ?? null,
        received_by: b.received_by ?? null,
        charge: text(cents(b.charge)),
      } satisfies Partial<Refund>);
      return null;
    }
    case "return": {
      if (!manage) return forbidden();
      if (r.status !== "paid") return wrong();
      if (r.line) return fail(409, "REFUND_ON_STATEMENT", "matched");
      const c = sourceOf(r)?.credit;
      if (c) c.open = text(cents(c.open) + cents(r.amount));
      r.status = "returned";
      r.returned_by_name = me.display_name;
      r.returned_at = now();
      r.return_reason = b.reason ?? null;
      return null;
    }
    case "match": {
      if (!manage) return forbidden();
      const l = r.suggestions.find((x) => x.line_id === b.line_id);
      if (!l) return fail(409, "LINE_DOES_NOT_FIT", "the line does not fit");
      r.line = l;
      r.suggestions = [];
      return null;
    }
    case "unmatch":
      if (!manage) return forbidden();
      if (!r.line) return wrong();
      r.suggestions = [r.line];
      r.line = null;
      return null;
    default:
      return fail(404, "NOT_FOUND", "no such step");
  }
}

export const refundHandlers = [
  http.get("*/api/v1/finance/refunds/options", ({ request }) => {
    const me = persona(request);
    if (!me) return forbidden();
    all();
    const customer = new URL(request.url).searchParams.get("customer_id") ?? "";
    return HttpResponse.json({
      sources: moneyOf(customer).credits.map((c) => ({
        credit: c,
        refundable: text(refundable(c)),
        preferred_method: preferred(c.method),
        may_request: at(me, "finance.refund.request", c.branch_id),
      })),
      unpaid: unpaid(customer),
      accounts: accounts.filter((a) => a.customer_id === customer),
      cash_limit: LIMIT,
    } satisfies Schemas["RefundOptionsDto"]);
  }),
  http.get("*/api/v1/finance/refunds", ({ request }) => {
    const me = persona(request);
    if (!me) return forbidden();
    const q = new URL(request.url).searchParams;
    const items = all()
      .filter((r) => sees(me, r))
      .filter((r) => !q.get("customer_id") || r.customer_id === q.get("customer_id"))
      .filter((r) => !q.get("payment_id") || r.payment_id === q.get("payment_id"))
      .filter((r) => !q.get("status") || r.status === q.get("status"))
      .filter((r) => q.get("open") !== "true" || OPEN.includes(r.status));
    return HttpResponse.json({ items, next_cursor: null });
  }),
  http.post("*/api/v1/finance/refunds", async ({ request }) => {
    const me = persona(request);
    if (!me) return forbidden();
    all();
    return ask(me, (await request.json()) as Schemas["CreateRefundRequest"]);
  }),
  http.get("*/api/v1/finance/refunds/:id", ({ request, params }) => {
    const me = persona(request);
    const r = all().find((x) => x.id === params.id);
    return me && r && sees(me, r)
      ? HttpResponse.json(r)
      : fail(404, "NOT_FOUND", "refund not found");
  }),
  http.post("*/api/v1/finance/refunds/:id/:step", async ({ request, params }) => {
    const me = persona(request);
    const r = all().find((x) => x.id === params.id);
    if (!me || !r || !sees(me, r)) return fail(404, "NOT_FOUND", "refund not found");
    const b = (await request.json()) as Body;
    if (b.expected_version !== r.version) return fail(409, "VERSION_CONFLICT", "changed");
    const bad = step(me, r, String(params.step), b);
    if (bad) return bad;
    r.version += 1;
    return HttpResponse.json(r);
  }),
  http.get("*/api/v1/customers/:id/refund-accounts", ({ params }) => {
    all();
    return HttpResponse.json(accounts.filter((a) => a.customer_id === params.id));
  }),
  http.post("*/api/v1/customers/:id/refund-accounts", async ({ request, params }) => {
    const me = persona(request);
    if (!me || !at(me, "finance.refund.request")) return forbidden();
    all();
    const b = (await request.json()) as Schemas["AddRefundAccountRequest"];
    if (b.kind === "mpesa" && !/^(\+?254|0)[17]\d{8}$/.test(b.number.replace(/\s/g, "")))
      return invalid({ number: "is not a Kenyan mobile number" });
    const number =
      b.kind === "mpesa" ? b.number.replace(/\s/g, "").replace(/^(\+?254|0)/, "+254") : b.number;
    if (accounts.some((a) => a.customer_id === params.id && a.number === number && !a.retired_at))
      return fail(409, "ACCOUNT_SAVED", "already saved");
    const a: Account = {
      ...account(String(params.id), number, b.holder_name, false),
      kind: b.kind,
      bank_name: b.bank_name ?? null,
      added_by_id: me.user_id,
      added_by_name: me.display_name,
      added_at: now(),
    };
    accounts = [...accounts, a];
    return HttpResponse.json(a, { status: 201 });
  }),
  http.post("*/api/v1/finance/refund-accounts/:id/:step", async ({ request, params }) => {
    const me = persona(request);
    const a = accounts.find((x) => x.id === params.id);
    if (!me || !a) return fail(404, "NOT_FOUND", "account not found");
    const b = (await request.json()) as { note?: string; reason?: string };
    if (params.step === "check") {
      if (!org(me, "finance.manage") && !org(me, "finance.approve")) return forbidden();
      if (a.added_by_id === me.user_id) return fail(409, "SELF_APPROVAL", "someone else");
      if (!b.note?.trim()) return invalid({ note: "say how it was checked" });
      a.checked_by_name = me.display_name;
      a.checked_at = now();
      a.check_note = b.note;
    } else {
      if (!org(me, "finance.manage") && a.added_by_id !== me.user_id) return forbidden();
      if (!b.reason?.trim()) return invalid({ reason: "say why" });
      a.retired_at = now();
      a.retire_reason = b.reason;
    }
    a.version += 1;
    return HttpResponse.json(a);
  }),
];
