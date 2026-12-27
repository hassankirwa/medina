//! Mock month-end (plan `finance` phase 9; designs A1, A2, J3, X1f). Like the API: the months
//! run from the first with an entry to this one; finance (`finance.manage`) asks to close when
//! every blocking check passes, the director (`finance.approve`, never the one who asked)
//! closes or sends back with a comment, and re-opens a closed month with a reason when no later
//! month is closed. The summary journals total the posted entries per journal and account with
//! the approved mapping's codes; each download is kept in the history. A manual adjustment must
//! balance, is refused into a closed month, is approved by the director (never its maker) and
//! posted by finance (never the approver) to the Adjustments journal. Seeded with one
//! adjustment waiting for the director, nothing posted, so the other mocks keep their entry
//! numbers. Every name and amount is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomer } from "./customers";
import { ACCOUNTS, mockEntries, postMockEntry } from "./finance";
import { mockStatementLines } from "./financeMatching";
import { effectiveMapping } from "./financeSettings";
import { branches, personas } from "./personas";
import { mockBillingSource } from "./procurement";
import type { TaskSource } from "./taskSource";

type Period = Schemas["PeriodDto"];
type Status = Schemas["PeriodStatusDto"];
type Adjustment = Schemas["ManualAdjustmentDto"];
type Export = Schemas["FinanceExportDto"];
type FieldErr = { field: string; message: string };

let state: {
  periods: Map<string, Period>;
  adjustments: Adjustment[];
  exports: Export[];
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
} = { periods: new Map(), adjustments: [], exports: [], keys: new Map(), seq: 0 };

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;

function nextId(): string {
  state.seq += 1;
  return `ca000000-0000-4000-8000-${String(state.seq).padStart(12, "0")}`;
}

// ---- money and months ----

const cents = (v: string) => {
  const neg = v.startsWith("-");
  const [i = "0", f = ""] = (neg ? v.slice(1) : v).split(".");
  const c = BigInt(i || "0") * 100n + BigInt((f + "00").slice(0, 2));
  return neg ? -c : c;
};
const text = (c: bigint) => {
  const neg = c < 0n;
  const a = neg ? -c : c;
  return `${neg ? "-" : ""}${a / 100n}.${String(a % 100n).padStart(2, "0")}`;
};
const AMOUNT = /^\d{1,12}(\.\d{1,2})?$/;

function today(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

const thisMonth = () => today().slice(0, 7);

function previous(month: string): string {
  let y = Number(month.slice(0, 4));
  let m = Number(month.slice(5, 7)) - 1;
  if (m === 0) {
    m = 12;
    y -= 1;
  }
  return `${y}-${String(m).padStart(2, "0")}`;
}

const LABEL = new Intl.DateTimeFormat("en-GB", { month: "long", year: "numeric", timeZone: "UTC" });
const label = (month: string) => LABEL.format(new Date(`${month}-01T00:00:00Z`));
const MONTH = /^\d{4}-(0[1-9]|1[0-2])$/;

function untouched(month: string): Period {
  return {
    month,
    status: "open",
    requested_by: null,
    requested_by_name: null,
    requested_at: null,
    changed_by_name: null,
    changed_at: null,
    events: [],
    version: 0,
  };
}

const period = (month: string) => state.periods.get(month) ?? untouched(month);
const statusOf = (month: string): Status => period(month).status;

/** The first month with an entry, or this one. */
function firstMonth(): string {
  const dates = mockEntries().map((e) => e.entry_date.slice(0, 7));
  return dates.reduce((a, b) => (b < a ? b : a), thisMonth());
}

function figures(month: string): Schemas["MonthFiguresDto"] {
  const inMonth = mockEntries().filter((e) => e.entry_date.startsWith(month));
  let d = 0n;
  let c = 0n;
  for (const e of inMonth)
    for (const l of e.lines) {
      if (l.side === "debit") d += cents(l.amount);
      else c += cents(l.amount);
    }
  const earlier = [...new Set(mockEntries().map((e) => e.entry_date.slice(0, 7)))]
    .filter((m) => m < month && statusOf(m) !== "closed")
    .sort();
  const later = [...state.periods.values()]
    .filter((p) => p.month > month && p.status === "closed")
    .map((p) => p.month)
    .sort();
  return {
    entries: inMonth.length,
    debits: text(d),
    credits: text(c),
    statement_lines_open: mockStatementLines().filter(
      (l) => l.date.startsWith(month) && (l.status === "unmatched" || l.status === "suggested"),
    ).length,
    bills_not_posted: 0,
    runs_not_paid: 0,
    adjustments_not_posted: state.adjustments.filter(
      (a) =>
        a.date.startsWith(month) && (a.status === "awaiting_approval" || a.status === "approved"),
    ).length,
    transfers_in_transit: 0,
    deliveries_not_invoiced: 0,
    deliveries_waiting_for_order: 0,
    credit_notes_not_posted: 0,
    branch_days_open: 0,
    items_unexplained: 0,
    statement_balances_open: 0,
    earlier_open: earlier[0] ?? null,
    later_closed: later.at(-1) ?? null,
  };
}

function checks(month: string, f: Schemas["MonthFiguresDto"]): Schemas["CheckItemDto"][] {
  const item = (
    key: string,
    lbl: string,
    ok: boolean,
    blocking: boolean,
    detail: string | null = null,
  ) => ({ key, label: lbl, ok, blocking, detail });
  const n = f.adjustments_not_posted;
  const lines = f.statement_lines_open;
  return [
    item("month_ended", "The month has ended", month < thisMonth(), true),
    item(
      "earlier_closed",
      "Earlier months are closed",
      f.earlier_open == null,
      true,
      f.earlier_open ? `${label(f.earlier_open)} is not closed` : null,
    ),
    item(
      "balanced",
      "Debits equal credits for the month",
      f.debits === f.credits,
      true,
      `${f.entries} entries · debits KES ${f.debits} · credits KES ${f.credits}`,
    ),
    item(
      "no_drafts",
      "No draft entries dated in this month",
      n === 0,
      true,
      n > 0 ? `${n} manual adjustment${n === 1 ? "" : "s"} not posted` : null,
    ),
    item(
      "statement_lines",
      "All statement lines matched or explained",
      lines === 0,
      true,
      lines > 0
        ? `${lines} M-Pesa or bank line${lines === 1 ? "" : "s"} to match or set aside`
        : null,
    ),
    item("transfers_in_transit", "Transfers in transit listed", true, false, "None in transit"),
    item("deliveries_invoiced", "All deliveries invoiced", true, true, null),
    item("credit_notes_posted", "No credit note left unposted", true, true, null),
    item("write_offs_decided", "No write-off left undecided", true, true, null),
    item("vat_relief_decided", "No VAT relief claim left undecided", true, true, null),
    item("written_off", "Written off this month", true, false, "Nothing written off"),
    item("stock_counts", "Stock counts listed", true, false, "No count approved"),
    item(
      "stock_valuation",
      "Stock valuation reviewed",
      true,
      false,
      "Totalled from stock records, outside the ledger",
    ),
  ];
}

function view(month: string): Schemas["PeriodViewDto"] {
  const f = figures(month);
  return { period: period(month), figures: f, checks: checks(month, f) };
}

function summary(month: string): Schemas["JournalSummaryDto"] {
  const mapping = effectiveMapping();
  const codes = new Map((mapping?.accounts ?? []).map((a) => [a.account_code, a.package_code]));
  const rows = new Map<string, Schemas["SummaryLineDto"] & { ids: Set<string> }>();
  for (const e of mockEntries().filter((x) => x.entry_date.startsWith(month)))
    for (const l of e.lines) {
      const key = `${e.journal_id}|${l.account_id}`;
      const r = rows.get(key) ?? {
        journal_id: e.journal_id,
        journal_code: e.journal_code,
        journal_name: e.journal_name,
        account_id: l.account_id,
        account_code: l.account_code,
        account_name: l.account_name,
        package_code: codes.get(l.account_code) ?? null,
        debit: "0.00",
        credit: "0.00",
        entries: 0,
        ids: new Set<string>(),
      };
      if (l.side === "debit") r.debit = text(cents(r.debit) + cents(l.amount));
      else r.credit = text(cents(r.credit) + cents(l.amount));
      r.ids.add(e.id);
      r.entries = r.ids.size;
      rows.set(key, r);
    }
  const lines = [...rows.values()]
    .sort(
      (a, b) =>
        a.journal_code.localeCompare(b.journal_code) ||
        a.account_code.localeCompare(b.account_code),
    )
    .map(({ ids: _, ...l }) => l);
  return {
    month,
    period_status: statusOf(month),
    lines,
    debits: text(lines.reduce((t, l) => t + cents(l.debit), 0n)),
    credits: text(lines.reduce((t, l) => t + cents(l.credit), 0n)),
    unmapped: [...new Set(lines.filter((l) => !l.package_code).map((l) => l.account_code))],
    mapping_approved: mapping != null,
  };
}

const COLUMNS =
  "month,journal_code,journal_name,account_code,account_name,package_code,debit,credit,entries";

function csvOf(s: Schemas["JournalSummaryDto"]): string {
  const q = (v: string) => (/[",\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v);
  return [
    COLUMNS,
    ...s.lines.map((l) =>
      [
        s.month,
        l.journal_code,
        l.journal_name,
        l.account_code,
        l.account_name,
        l.package_code ?? "",
        l.debit,
        l.credit,
        String(l.entries),
      ]
        .map(q)
        .join(","),
    ),
  ].join("\n");
}

// ---- adjustments ----

const accountById = (id: string) => ACCOUNTS.find((a) => a.id === id);

function supplierName(id: string): string {
  return mockBillingSource().suppliers.find((s) => s.id === id)?.name ?? "Supplier";
}

/** The ADJ entry an adjustment posts, as the API's posting service does. */
function post(a: Adjustment, by: Me): void {
  const branch = Object.values(branches).find((b) => b.id === a.branch_id) ?? branches.main;
  const entry = postMockEntry({
    date: a.date,
    journal: "ADJ",
    branch: { id: branch.id, name: branch.name },
    source: "manual_adjustment",
    sourceId: a.id,
    by,
    description: `${a.code}: ${a.description}`,
    lines: a.lines.map((l) => ({
      account_code: l.account_code,
      side: l.debit ? "debit" : "credit",
      amount: (l.debit ?? l.credit)!,
      customer: l.customer_id ? { id: l.customer_id, name: l.customer_name ?? "" } : undefined,
      supplier: l.supplier_id ? { id: l.supplier_id, name: l.supplier_name ?? "" } : undefined,
      text: l.description ?? undefined,
    })),
  });
  a.entry_id = entry.id;
  a.entry_code = entry.code;
}

function create(
  body: Schemas["ManualAdjustmentRequest"],
  by: Me,
  at = new Date().toISOString(),
): Adjustment | ReturnType<typeof err> {
  const fields: FieldErr[] = [];
  const date = body.date || today();
  if (!body.branch_id) fields.push({ field: "branch_id", message: "is required" });
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date) || date > today())
    fields.push({ field: "date", message: "is a date, not in the future" });
  const description = (body.description ?? "").trim();
  if (!description) fields.push({ field: "description", message: "is required" });
  if (body.lines.length < 2) fields.push({ field: "lines", message: "needs at least 2 lines" });
  let d = 0n;
  let c = 0n;
  body.lines.forEach((l, i) => {
    const dv = l.debit && AMOUNT.test(l.debit) ? cents(l.debit) : 0n;
    const cv = l.credit && AMOUNT.test(l.credit) ? cents(l.credit) : 0n;
    if (!l.account_id) fields.push({ field: `lines[${i}].account_id`, message: "is required" });
    if (dv > 0n === cv > 0n)
      fields.push({ field: `lines[${i}].debit`, message: "a debit or a credit, not both" });
    d += dv;
    c += cv;
  });
  if (fields.length === 0 && d !== c)
    fields.push({
      field: "lines",
      message: `not balanced: debits KES ${text(d)}, credits KES ${text(c)}`,
    });
  if (fields.length) return err(422, "VALIDATION_FAILED", "Check the fields.", fields);
  // The ledger's rules, as the trial posting runs them.
  for (const l of body.lines) {
    const a = accountById(l.account_id!);
    if (!a || !a.active) return err(409, "ENTRY_RULES", "an account is missing or inactive");
    if (a.kind === "receivable" && !l.customer_id)
      return err(409, "ENTRY_RULES", "a receivables line needs its customer");
    if (a.kind === "payable" && !l.supplier_id)
      return err(409, "ENTRY_RULES", "a payables line needs its supplier");
  }
  if (statusOf(date.slice(0, 7)) === "closed")
    return err(409, "PERIOD_CLOSED", `${label(date.slice(0, 7))} is closed`);
  const branch = Object.values(branches).find((b) => b.id === body.branch_id);
  if (!branch)
    return err(422, "VALIDATION_FAILED", "Check the fields.", [
      { field: "branch_id", message: "is not a branch" },
    ]);
  const number =
    state.adjustments.filter((x) => x.code.startsWith(`MA-${date.slice(0, 4)}`)).length + 1;
  const statement = body.statement_line_id
    ? mockStatementLines().find((l) => l.id === body.statement_line_id)
    : undefined;
  const adjustment: Adjustment = {
    id: nextId(),
    code: `MA-${date.slice(0, 4)}-${String(number).padStart(5, "0")}`,
    branch_id: branch.id,
    branch_name: branch.name,
    date,
    description,
    statement_line_id: statement?.id ?? null,
    statement_reference: statement?.reference ?? null,
    total: text(d),
    status: "awaiting_approval",
    created_by: by.user_id,
    created_by_name: by.display_name,
    created_at: at,
    decided_by: null,
    decided_by_name: null,
    decided_at: null,
    decision_comment: null,
    posted_by_name: null,
    posted_at: null,
    entry_id: null,
    entry_code: null,
    lines: body.lines.map((l) => {
      const a = accountById(l.account_id!)!;
      const debit = l.debit && cents(l.debit) > 0n ? text(cents(l.debit)) : null;
      const credit = l.credit && cents(l.credit) > 0n ? text(cents(l.credit)) : null;
      return {
        account_id: a.id,
        account_code: a.code,
        account_name: a.name,
        customer_id: l.customer_id ?? null,
        customer_name: l.customer_id ? (mockCustomer(l.customer_id)?.name ?? null) : null,
        supplier_id: l.supplier_id ?? null,
        supplier_name: l.supplier_id ? supplierName(l.supplier_id) : null,
        description: l.description ?? null,
        debit,
        credit,
      };
    }),
    version: 1,
  };
  state.adjustments.unshift(adjustment);
  return adjustment;
}

export function resetFinanceMonthEnd(): void {
  state = { periods: new Map(), adjustments: [], exports: [], keys: new Map(), seq: 0 };
  // September and October are closed; November waits for the director: finance asked on 3
  // December.
  const finance = meOf("finance");
  const director = meOf("director");
  for (const [month, asked, closed] of [
    ["2026-09", "2026-10-02T09:00:00Z", "2026-10-03T11:30:00Z"],
    ["2026-10", "2026-11-03T09:00:00Z", "2026-11-04T10:15:00Z"],
  ] as const)
    state.periods.set(month, {
      month,
      status: "closed",
      requested_by: null,
      requested_by_name: null,
      requested_at: null,
      changed_by_name: director.display_name,
      changed_at: closed,
      events: [
        { action: "close_requested", by_name: finance.display_name, at: asked, comment: null },
        { action: "closed", by_name: director.display_name, at: closed, comment: null },
      ],
      version: 3,
    });
  const asked = "2026-12-03T16:20:00Z";
  state.periods.set("2026-11", {
    month: "2026-11",
    status: "closing",
    requested_by: finance.user_id,
    requested_by_name: finance.display_name,
    requested_at: asked,
    changed_by_name: finance.display_name,
    changed_at: asked,
    events: [
      { action: "close_requested", by_name: finance.display_name, at: asked, comment: null },
    ],
    version: 1,
  });
  const coast = "c2000000-0000-4000-8000-000000000118";
  const bad = ACCOUNTS.find((a) => a.code === "6100")!;
  const receivables = ACCOUNTS.find((a) => a.code === "1100")!;
  create(
    {
      branch_id: branches.mombasa.id,
      date: "2026-12-08",
      description: "Write off a short payment Coast Care disputes",
      lines: [
        { account_id: bad.id, debit: "120.60", description: "Short payment, INV-0231" },
        { account_id: receivables.id, customer_id: coast, credit: "120.60" },
      ],
    },
    meOf("finance"),
    "2026-12-08T09:40:00Z",
  );
}
// Seeded on load like the other finance mocks: it posts nothing, so entry numbers stay.
resetFinanceMonthEnd();

/** My Tasks: adjustments waiting for the director, organization-wide. */
export function adjustmentTaskSources(): TaskSource[] {
  return state.adjustments.map((a) => ({
    task: {
      type: "manual_adjustment" as const,
      document_id: a.id,
      number: Number(a.code.slice(-5)),
      title: a.code,
      collection: null,
      agreement_id: null,
      agreement_new: false,
      line_no: null,
      requested_by: a.created_by_name,
      requested_at: a.created_at,
      branch: { id: a.branch_id, name: a.branch_name },
      stake: [
        { kind: "total" as const, amount: a.total },
        { kind: "party" as const, name: a.description },
        { kind: "lines" as const, count: a.lines.length },
      ],
    },
    waiting: a.status === "awaiting_approval",
    makers: [a.created_by],
    permission: "finance.approve",
    checkedAt: null,
    decidedBy: a.decided_by ?? null,
    decision:
      a.status === "rejected" ? ("rejected" as const) : a.decided_by ? ("approved" as const) : null,
    decidedAt: a.decided_at ?? null,
  }));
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
const has = (me: Me, p: string) => me.organization_permissions.includes(p);
const reads = (me: Me) =>
  has(me, "finance.manage") || has(me, "finance.read") || has(me, "finance.approve");
const isErr = (x: unknown): x is ReturnType<typeof err> =>
  typeof x === "object" && x !== null && "status" in x && "body" in x;

function reader(request: Request): Me | ReturnType<typeof err> {
  const me = who(request);
  if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
  if (!reads(me)) return err(403, "FORBIDDEN", "You need finance.read.");
  return me;
}

/** A retry with the same Idempotency-Key answers as the first time. */
function once(request: Request, run: () => { status: number; body: unknown }) {
  const key = request.headers.get("Idempotency-Key");
  if (!key) return json(err(422, "VALIDATION_FAILED", "Idempotency-Key header is required"));
  const seen = state.keys.get(key);
  if (seen) return json(seen);
  const r = run();
  if (r.status < 500) state.keys.set(key, r);
  return json(r);
}

function stepPeriod(
  me: Me,
  month: string,
  step: string,
  body: { expected_version: number; comment?: string | null },
) {
  const need = step === "request-close" ? "finance.manage" : "finance.approve";
  if (!has(me, need)) return err(403, "FORBIDDEN", `You need ${need}.`);
  const comment = (body.comment ?? "").trim();
  if ((step === "send-back" || step === "reopen") && !comment)
    return err(422, "VALIDATION_FAILED", "Check the fields.", [
      { field: "comment", message: "is required" },
    ]);
  const p = { ...period(month), events: [...period(month).events] };
  if (p.version !== body.expected_version)
    return err(409, "VERSION_CONFLICT", "the month changed since you read it");
  if (step === "close" && p.requested_by === me.user_id)
    return err(403, "SELF_APPROVAL", "you asked to close this month");
  const wants: Record<string, Status> = {
    "request-close": "open",
    close: "closing",
    "send-back": "closing",
    reopen: "closed",
  };
  if (p.status !== wants[step]) return err(409, "INVALID_STATE", `${label(month)} is ${p.status}`);
  const f = figures(month);
  if (step === "request-close" || step === "close") {
    const bad = checks(month, f).filter((c) => c.blocking && !c.ok);
    if (bad.length)
      return err(
        409,
        "CLOSE_CHECKS",
        `${label(month)} can't close yet: ${bad.map((c) => c.label).join("; ")}`,
      );
  }
  if (step === "reopen" && f.later_closed)
    return err(409, "LATER_MONTH_CLOSED", `${label(f.later_closed)} is closed after it`);
  const at = new Date().toISOString();
  const to: Record<string, [Status, string]> = {
    "request-close": ["closing", "close_requested"],
    close: ["closed", "closed"],
    "send-back": ["open", "sent_back"],
    reopen: ["open", "reopened"],
  };
  const [status, action] = to[step]!;
  p.status = status;
  p.requested_by = status === "closing" ? me.user_id : null;
  p.requested_by_name = status === "closing" ? me.display_name : null;
  p.requested_at = status === "closing" ? at : null;
  p.changed_by_name = me.display_name;
  p.changed_at = at;
  p.events.push({ action, by_name: me.display_name, at, comment: comment || null });
  p.version += 1;
  state.periods.set(month, p);
  return { status: 200, body: view(month) };
}

function stepAdjustment(
  me: Me,
  id: string,
  step: string,
  body: { expected_version: number; comment?: string | null },
) {
  const approving = step === "approve" || step === "reject";
  const need = approving ? "finance.approve" : "finance.manage";
  if (!has(me, need)) return err(403, "FORBIDDEN", `You need ${need}.`);
  const comment = (body.comment ?? "").trim();
  if (step === "reject" && !comment)
    return err(422, "VALIDATION_FAILED", "Check the fields.", [
      { field: "comment", message: "is required" },
    ]);
  const a = state.adjustments.find((x) => x.id === id);
  if (!a) return err(404, "NOT_FOUND", "manual adjustment not found");
  if (approving && a.created_by === me.user_id)
    return err(403, "SELF_APPROVAL", "you made this adjustment");
  if (step === "post" && a.decided_by === me.user_id)
    return err(403, "SELF_APPROVAL", "you approved this adjustment");
  if (a.version !== body.expected_version)
    return err(409, "VERSION_CONFLICT", "the adjustment changed since you read it");
  const ok =
    (approving && a.status === "awaiting_approval") ||
    (step === "post" && a.status === "approved") ||
    (step === "cancel" && (a.status === "awaiting_approval" || a.status === "approved"));
  if (!ok) return err(409, "INVALID_STATE", `this adjustment is ${a.status.replace("_", " ")}`);
  const at = new Date().toISOString();
  if (step === "post") {
    if (statusOf(a.date.slice(0, 7)) === "closed")
      return err(409, "PERIOD_CLOSED", `${label(a.date.slice(0, 7))} is closed`);
    post(a, me);
    a.status = "posted";
    a.posted_by_name = me.display_name;
    a.posted_at = at;
  } else if (step === "cancel") {
    a.status = "cancelled";
    a.decided_by = null;
    a.decided_by_name = null;
    a.decided_at = null;
  } else {
    a.status = step === "approve" ? "approved" : "rejected";
    a.decided_by = me.user_id;
    a.decided_by_name = me.display_name;
    a.decided_at = at;
    a.decision_comment = comment || null;
  }
  a.version += 1;
  return { status: 200, body: a };
}

export const financeMonthEndHandlers = [
  http.get("*/api/v1/finance/periods", ({ request }) => {
    const me = reader(request);
    if (isErr(me)) return json(me);
    const out: Period[] = [];
    const first = firstMonth();
    for (let m = thisMonth(); m >= first; m = previous(m)) out.push({ ...period(m), events: [] });
    return HttpResponse.json({ items: out });
  }),

  http.get("*/api/v1/finance/periods/:month", ({ request, params }) => {
    const me = reader(request);
    if (isErr(me)) return json(me);
    const month = String(params.month);
    if (!MONTH.test(month))
      return json(
        err(422, "VALIDATION_FAILED", "Check the month.", [{ field: "month", message: "YYYY-MM" }]),
      );
    return HttpResponse.json(view(month));
  }),

  http.get("*/api/v1/finance/periods/:month/summary", ({ request, params }) => {
    const me = reader(request);
    if (isErr(me)) return json(me);
    return HttpResponse.json(summary(String(params.month)));
  }),

  http.get("*/api/v1/finance/periods/:month/exports", ({ request, params }) => {
    const me = reader(request);
    if (isErr(me)) return json(me);
    return HttpResponse.json({
      items: state.exports.filter((x) => x.month === String(params.month)),
    });
  }),

  http.post("*/api/v1/finance/periods/:month/exports", ({ request, params }) => {
    const me = reader(request);
    if (isErr(me)) return json(me);
    const month = String(params.month);
    const format = new URL(request.url).searchParams.get("format") === "xlsx" ? "xlsx" : "csv";
    const s = summary(month);
    state.exports.unshift({
      id: nextId(),
      month,
      format,
      period_status: s.period_status,
      rows: s.lines.length,
      debits: s.debits,
      credits: s.credits,
      exported_by_name: me.display_name,
      exported_at: new Date().toISOString(),
    });
    const csv = csvOf(s);
    return new HttpResponse(format === "csv" ? csv : `PK mock workbook\n${csv}`, {
      status: 200,
      headers: {
        "Content-Type":
          format === "csv"
            ? "text/csv; charset=utf-8"
            : "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "Content-Disposition": `attachment; filename="journals-${month}.${format}"`,
      },
    });
  }),

  http.post("*/api/v1/finance/periods/:month/:step", async ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as { expected_version: number; comment?: string | null };
    return once(request, () => stepPeriod(me, String(params.month), String(params.step), body));
  }),

  http.get("*/api/v1/finance/adjustments", ({ request }) => {
    const me = reader(request);
    if (isErr(me)) return json(me);
    const status = new URL(request.url).searchParams.get("status");
    return HttpResponse.json({
      items: state.adjustments
        .filter((a) => !status || a.status === status)
        .map((a) => ({ ...a, lines: [] })),
      next_cursor: null,
    });
  }),

  http.post("*/api/v1/finance/adjustments", async ({ request }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!has(me, "finance.manage")) return json(err(403, "FORBIDDEN", "You need finance.manage."));
    const body = (await request.json()) as Schemas["ManualAdjustmentRequest"];
    return once(request, () => {
      const r = create(body, me);
      return isErr(r) ? r : { status: 201, body: r };
    });
  }),

  http.get("*/api/v1/finance/adjustments/:id", ({ request, params }) => {
    const me = reader(request);
    if (isErr(me)) return json(me);
    const a = state.adjustments.find((x) => x.id === String(params.id));
    return a ? HttpResponse.json(a) : json(err(404, "NOT_FOUND", "manual adjustment not found"));
  }),

  http.post("*/api/v1/finance/adjustments/:id/:step", async ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as { expected_version: number; comment?: string | null };
    return once(request, () => stepAdjustment(me, String(params.id), String(params.step), body));
  }),
];
