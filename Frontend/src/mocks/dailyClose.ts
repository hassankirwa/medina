//! Daily closing in the mock (finance F5): one till per branch with fixed takings, a blind
//! count, notes, close by someone else when the cash differs, reopen; finance's page, open
//! items, money moved between accounts and statement closing balances. Every value is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockJournals } from "./finance";
import { branches, personas } from "./personas";

type Day = Schemas["BranchDayDto"];
type Transfer = Schemas["MoneyTransferDto"];
type Item = Schemas["ReconciliationItemDto"];
type Balance = Schemas["StatementBalanceDto"];

const cents = (s: string | null | undefined) => Math.round(Number(s ?? 0) * 100);
const text = (c: number) => (c / 100).toFixed(2);

/** Nairobi's date, `back` days ago. */
export function mockDay(back = 0): string {
  return new Date(Date.now() + 3 * 3_600_000 - back * 86_400_000).toISOString().slice(0, 10);
}

let days: Day[] = [];
let transfers: Transfer[] = [];
let items: Item[] = [];
let balances: Record<string, Pick<Balance, "closing_balance" | "explanation">> = {};
let seq = 0;

const uid = (n: number) => `5d000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

/** Each day: 1,000 in the till, 12,000 taken, and what was banked. */
function cashOf(branch: string, day: string): Schemas["CashDayDto"] {
  const banked = transfers
    .filter(
      (t) =>
        t.kind === "banking" &&
        t.branch_id === branch &&
        t.sent_on === day &&
        t.status !== "cancelled",
    )
    .reduce((n, t) => n + cents(t.amount), 0);
  return {
    opening: "1000.00",
    received: "12000.00",
    returned: "0.00",
    banked: text(banked),
    other: "0.00",
    expected: text(1_300_000 - banked),
  };
}

export function resetDailyClose(): void {
  seq = 0;
  balances = {};
  transfers = [
    {
      id: uid(++seq),
      code: "TRF-2026-00001",
      kind: "transfer",
      branch_id: branches.main.id,
      branch_name: branches.main.name,
      from_journal_id: uid(901),
      from_name: "M-Pesa till: Main",
      from_cash: false,
      to_journal_id: uid(902),
      to_name: "Gulf: Main",
      amount: "15000.00",
      charge: "35.00",
      sent_on: mockDay(1),
      reference: "SYN0MOVE01",
      note: null,
      status: "in_transit",
      arrived_on: null,
      recorded_by_name: "Joyce Otieno",
      recorded_at: `${mockDay(1)}T12:00:00Z`,
      cancel_reason: null,
      version: 1,
      lines: [],
      suggestions: [
        {
          side: "in",
          line_id: uid(801),
          line_version: 1,
          date: mockDay(1),
          reference: "SYNFT001",
          details: "TRANSFER",
          amount: "15000.00",
        },
      ],
    },
  ];
  items = [
    {
      kind: "not_on_statement",
      object_id: uid(701),
      branch_id: branches.main.id,
      branch_name: branches.main.name,
      date: mockDay(4),
      amount: "2500.00",
      other_amount: null,
      reference: "SYN0LOST01",
      who: "Coast Care Pharmacy",
      explanation: null,
      explained_by_name: null,
      explained_at: null,
    },
    {
      kind: "no_customer",
      object_id: uid(702),
      branch_id: branches.mombasa.id,
      branch_name: branches.mombasa.name,
      date: mockDay(1),
      amount: "80.00",
      other_amount: null,
      reference: "SYN0WHO001",
      who: null,
      explanation: null,
      explained_by_name: null,
      explained_at: null,
    },
  ];
  // Yesterday at the main branch: a clerk counted 500 too little and said why.
  days = [
    {
      id: uid(++seq),
      branch_id: branches.main.id,
      branch_name: branches.main.name,
      day: mockDay(1),
      status: "counted",
      cash: cashOf(branches.main.id, mockDay(1)),
      counted: "12500.00",
      difference: "-500.00",
      difference_reason: "Wrong change given",
      till_stated: null,
      till_explanation: null,
      gulf_explanation: null,
      counted_by: uid(601),
      counted_by_name: "Synthetic Clerk",
      counted_at: `${mockDay(1)}T15:00:00Z`,
      closed_by_name: null,
      closed_at: null,
      reopened_by_name: null,
      reopened_at: null,
      reopen_reason: null,
      difference_entry_id: null,
      version: 2,
      counts: [],
    },
  ];
}

resetDailyClose();

function fail(status: number, code: string, message: string, field?: string) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-daily-close",
      details: field ? { fields: [{ field, message }] } : {},
    },
    { status },
  );
}

function persona(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace("Bearer mock:", "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const at = (me: Me, branch: unknown, ...perms: string[]) =>
  me.branches.some((b) => b.branch.id === branch && b.permissions.some((p) => perms.includes(p)));
const org = (me: Me, ...perms: string[]) =>
  me.organization_permissions.some((p) => perms.includes(p));
const reads = (me: Me) => org(me, "finance.read", "finance.manage", "finance.approve");
const forbidden = () => fail(403, "FORBIDDEN", "Your roles don't allow this.");

const quiet = { recorded: "0.00", statement: null, state: "agrees" };

function blockers(me: Me, branch: string, day: string, r: Day | undefined) {
  const out: Schemas["DayBlockerDto"][] = [];
  const add = (code: string) => out.push({ code, message: code });
  if (days.some((d) => d.branch_id === branch && d.day < day && d.status !== "closed"))
    add("EARLIER_DAY_OPEN");
  if (!r) add("NOT_COUNTED");
  else {
    if (cashOf(branch, day).expected !== r.cash.expected) add("CASH_MOVED");
    if (cents(r.difference) !== 0) {
      if (!r.difference_reason) add("DIFFERENCE_REASON");
      if (r.counted_by === me.user_id) add("SAME_PERSON");
    }
  }
  return out;
}

function view(me: Me, branch: string, day: string): Schemas["BranchDayViewDto"] {
  const r = days.find((d) => d.branch_id === branch && d.day === day && d.status !== "reopened");
  const closed = days
    .filter((d) => d.branch_id === branch && d.status === "closed")
    .map((d) => d.day)
    .sort();
  return {
    branch_id: branch,
    branch_name: Object.values(branches).find((b) => b.id === branch)?.name ?? "Branch",
    day,
    record: r ?? null,
    cash: r?.cash ?? null,
    till: quiet,
    gulf: quiet,
    last_closed: closed.at(-1) ?? null,
    blockers: r?.status === "closed" ? [] : blockers(me, branch, day, r),
    can_count: r?.status !== "closed" && at(me, branch, "finance.counter", "finance.till.close"),
    can_close: at(me, branch, "finance.till.close") || org(me, "finance.approve"),
  };
}

const now = () => new Date().toISOString();

export const dailyCloseHandlers = [
  http.get("*/api/v1/finance/branch-days/day", ({ request }) => {
    const me = persona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again");
    const q = new URL(request.url).searchParams;
    const branch = q.get("branch_id") ?? "";
    if (!reads(me) && !at(me, branch, "finance.counter", "finance.till.close")) return forbidden();
    return HttpResponse.json(view(me, branch, q.get("day") ?? mockDay()));
  }),
  http.get("*/api/v1/finance/branch-days", ({ request }) => {
    const branch = new URL(request.url).searchParams.get("branch_id");
    return HttpResponse.json(
      days
        .filter((d) => !branch || d.branch_id === branch)
        .sort((a, b) => b.day.localeCompare(a.day)),
    );
  }),
  http.post("*/api/v1/finance/branch-days", async ({ request }) => {
    const me = persona(request);
    const b = (await request.json()) as Schemas["CountCashRequest"];
    if (!me || !at(me, b.branch_id, "finance.counter", "finance.till.close")) return forbidden();
    const day = b.day ?? mockDay();
    if (!/^\d+(\.\d{1,2})?$/.test(b.counted))
      return fail(422, "VALIDATION_FAILED", "must be an amount", "counted");
    const old = days.find((d) => d.branch_id === b.branch_id && d.day === day);
    if (old?.status === "closed") return fail(409, "DAY_CLOSED", "The day is closed");
    if (old?.status === "counted" && !b.reason?.trim())
      return fail(422, "VALIDATION_FAILED", "say why it is counted again", "reason");
    const cash = cashOf(b.branch_id, day);
    const count = {
      counted: text(cents(b.counted)),
      expected: cash.expected,
      reason: b.reason ?? null,
      counted_by_name: me.display_name,
      counted_at: now(),
    };
    const next: Day = {
      ...(old ?? days[0]!),
      id: old?.id ?? uid(++seq),
      branch_id: b.branch_id,
      branch_name: view(me, b.branch_id, day).branch_name,
      day,
      status: "counted",
      cash,
      counted: count.counted,
      difference: text(cents(b.counted) - cents(cash.expected)),
      difference_reason: null,
      counted_by: me.user_id,
      counted_by_name: me.display_name,
      counted_at: count.counted_at,
      closed_by_name: null,
      closed_at: null,
      version: (old?.version ?? 0) + 1,
      counts: [...(old?.counts ?? []), count],
    };
    days = [...days.filter((d) => d !== old), next];
    return HttpResponse.json(next, { status: 201 });
  }),
  http.post("*/api/v1/finance/branch-days/:id/:step", async ({ request, params }) => {
    const me = persona(request);
    const d = days.find((x) => x.id === params.id);
    if (!me || !d) return fail(404, "NOT_FOUND", "branch day not found");
    const b = (await request.json()) as Schemas["NoteBranchDayRequest"] & { reason?: string };
    if (b.expected_version !== d.version) return fail(409, "VERSION_CONFLICT", "changed");
    const closes = at(me, d.branch_id, "finance.till.close") || org(me, "finance.approve");
    if (params.step === "notes") {
      d.difference_reason = b.difference_reason ?? d.difference_reason;
      d.till_stated = b.till_stated ?? d.till_stated;
      d.till_explanation = b.till_explanation ?? d.till_explanation;
      d.gulf_explanation = b.gulf_explanation ?? d.gulf_explanation;
    } else if (!closes) return forbidden();
    else if (params.step === "close") {
      const first = blockers(me, d.branch_id, d.day, d)[0];
      if (first) return fail(409, first.code, first.message);
      d.status = "closed";
      d.closed_by_name = me.display_name;
      d.closed_at = now();
    } else {
      if (!b.reason?.trim()) return fail(422, "VALIDATION_FAILED", "say why", "reason");
      d.status = "reopened";
      d.reopen_reason = b.reason;
      d.closed_by_name = null;
      d.closed_at = null;
    }
    d.version += 1;
    return HttpResponse.json(d);
  }),
  http.get("*/api/v1/finance/reconciliation", ({ request }) => {
    const me = persona(request);
    if (!me || !reads(me)) return forbidden();
    const day = new URL(request.url).searchParams.get("day") ?? mockDay(1);
    return HttpResponse.json({
      day,
      items: [...items].sort((a, b) => Number(!!a.explanation) - Number(!!b.explanation)),
      branches: [branches.main, branches.mombasa, branches.kisumu].map((b) => {
        const d = days.find((x) => x.branch_id === b.id && x.day === day);
        const open = items.filter((i) => i.branch_id === b.id && !i.explanation);
        const loose = open.filter((i) => i.kind === "no_customer");
        return {
          branch_id: b.id,
          branch_code: b.code,
          branch_name: b.name,
          day_status: d?.status ?? "not_counted",
          counted: d?.counted ?? null,
          difference: d?.difference ?? null,
          till: quiet,
          gulf: quiet,
          unmatched_lines: loose.length,
          unmatched_amount: text(loose.reduce((n, i) => n + cents(i.amount), 0)),
          not_on_statement: open.filter((i) => i.kind === "not_on_statement").length,
        };
      }),
    } satisfies Schemas["DailyReconciliationDto"]);
  }),
  http.post("*/api/v1/finance/reconciliation/explanations", async ({ request }) => {
    const me = persona(request);
    if (!me || !org(me, "finance.manage")) return forbidden();
    const b = (await request.json()) as Schemas["ExplainItemRequest"];
    const i = items.find((x) => x.kind === b.kind && x.object_id === b.object_id);
    if (!i) return fail(404, "NOT_FOUND", "open item not found");
    if (i.explanation) return fail(409, "ALREADY_EXPLAINED", "already explained");
    i.explanation = b.reason;
    i.explained_by_name = me.display_name;
    i.explained_at = now();
    return new HttpResponse(null, { status: 204 });
  }),
  http.get("*/api/v1/finance/money-transfers", ({ request }) => {
    const q = new URL(request.url).searchParams;
    return HttpResponse.json(
      transfers.filter(
        (t) =>
          (!q.get("branch_id") || t.branch_id === q.get("branch_id")) &&
          (q.get("open") !== "true" || t.status === "in_transit"),
      ),
    );
  }),
  http.post("*/api/v1/finance/bankings", async ({ request }) => {
    const me = persona(request);
    const b = (await request.json()) as Schemas["BankCashRequest"];
    if (!me || !at(me, b.branch_id, "finance.counter", "finance.till.close")) return forbidden();
    if (transfers.some((t) => t.reference === b.reference && t.status !== "cancelled"))
      return fail(409, "SLIP_USED", "this deposit slip is already recorded");
    return HttpResponse.json(record(me, "banking", b.branch_id, b), { status: 201 });
  }),
  http.post("*/api/v1/finance/money-transfers", async ({ request }) => {
    const me = persona(request);
    if (!me || !org(me, "finance.manage")) return forbidden();
    const b = (await request.json()) as Schemas["MoneyTransferRequest"];
    return HttpResponse.json(record(me, "transfer", branches.main.id, b), { status: 201 });
  }),
  http.post("*/api/v1/finance/money-transfers/:id/:step", async ({ request, params }) => {
    const me = persona(request);
    const t = transfers.find((x) => x.id === params.id);
    if (!me || !t) return fail(404, "NOT_FOUND", "transfer not found");
    if (!org(me, "finance.manage") && !(params.step === "cancel" && t.kind === "banking"))
      return forbidden();
    const b = (await request.json()) as { line_id?: string; reason?: string };
    if (params.step === "match") {
      const l = t.suggestions.find((x) => x.line_id === b.line_id);
      if (!l) return fail(409, "LINE_DOES_NOT_FIT", "the line does not fit");
      t.suggestions = [];
      t.lines = [...t.lines, l];
      if (l.side === "in") {
        t.status = "arrived";
        t.arrived_on = l.date;
      }
    } else if (params.step === "unmatch") {
      const l = t.lines.find((x) => x.line_id === b.line_id);
      if (!l) return fail(404, "NOT_FOUND", "line not found");
      t.lines = t.lines.filter((x) => x !== l);
      t.suggestions = [l];
      t.status = "in_transit";
      t.arrived_on = null;
    } else {
      t.status = "cancelled";
      t.cancel_reason = b.reason ?? null;
    }
    t.version += 1;
    return HttpResponse.json(t);
  }),
  http.get("*/api/v1/finance/statement-balances", ({ request }) => {
    const month = new URL(request.url).searchParams.get("month") ?? "";
    return HttpResponse.json([balance(month)]);
  }),
  http.post("*/api/v1/finance/statement-balances", async ({ request }) => {
    const me = persona(request);
    if (!me || !org(me, "finance.manage")) return forbidden();
    const b = (await request.json()) as Schemas["StatementBalanceRequest"];
    if (cents(b.closing_balance) !== cents(LEDGER) && !b.explanation)
      return fail(422, "VALIDATION_FAILED", "explain the difference", "explanation");
    balances[b.month] = {
      closing_balance: text(cents(b.closing_balance)),
      explanation: b.explanation ?? null,
    };
    return HttpResponse.json(balance(b.month));
  }),
];

const LEDGER = "3100.00";

function balance(month: string): Balance {
  const b = balances[month];
  const j = mockJournals().find((x) => x.kind === "mpesa")!;
  const difference = b?.closing_balance ? cents(b.closing_balance) - cents(LEDGER) : null;
  return {
    journal_id: j.id,
    journal_name: j.name,
    branch_name: branches.main.name,
    ledger_balance: LEDGER,
    closing_balance: b?.closing_balance ?? null,
    difference: difference === null ? null : text(difference),
    explanation: b?.explanation ?? null,
    state: difference === null ? "missing" : difference === 0 ? "agrees" : "explained",
    recorded_by_name: null,
    recorded_at: null,
  };
}

function record(
  me: Me,
  kind: "banking" | "transfer",
  branch: string,
  b: Partial<Schemas["MoneyTransferRequest"]> & { amount: string },
): Transfer {
  const name = view(me, branch, mockDay()).branch_name;
  const of = (id: string | undefined) => mockJournals().find((j) => j.id === id)?.name;
  const t: Transfer = {
    id: uid(++seq),
    code: `TRF-2026-${String(transfers.length + 1).padStart(5, "0")}`,
    kind,
    branch_id: branch,
    branch_name: name,
    from_journal_id: b.from_journal_id ?? uid(903),
    from_name: of(b.from_journal_id) ?? `Cash: ${name}`,
    from_cash: kind === "banking",
    to_journal_id: b.to_journal_id ?? uid(902),
    to_name: of(b.to_journal_id) ?? `Gulf: ${name}`,
    amount: text(cents(b.amount)),
    charge: text(cents(b.charge)),
    sent_on: b.day ?? mockDay(),
    reference: b.reference ?? null,
    note: b.note ?? null,
    status: "in_transit",
    arrived_on: null,
    recorded_by_name: me.display_name,
    recorded_at: now(),
    cancel_reason: null,
    version: 1,
    lines: [],
    suggestions: [],
  };
  transfers = [t, ...transfers];
  return t;
}
