//! Collections in mock mode (plan `finance` phase 8.5, 8.8; designs F11, F11p): the worklist,
//! assignment, promises to pay and notes. Like the API: the worklist is for collectors
//! (`finance.collections`) and finance readers; recording needs `finance.collections`; a promise
//! is due within 30 days and replaces the customer's open one; notes are append-only. The
//! worklist's overdue figures are seeded (the ledger mock's invoices are not overdue yet):
//! Jamii Dispensary 124 days, Lakeview Chemists with a broken promise, Coast Care with an open
//! one, Uhuru Clinic unassigned. Calls come from the telesales mock.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomer } from "./customers";
import { readPromisesFrom } from "./financeCredit";
import { personas } from "./personas";
import { lastCollectionCall } from "./telesales";

type PromiseDto = Schemas["PromiseDto"];
type Note = Schemas["CollectionNoteDto"];
type Result = { status: number; body: unknown };

interface Seeded {
  code: string;
  overdue: string;
  oldest: number;
}

interface StoredPromise extends Omit<PromiseDto, "status"> {
  superseded: boolean;
}

interface State {
  rows: Seeded[];
  assignee: Map<string, string | null>;
  promises: StoredPromise[];
  notes: Note[];
  keys: Map<string, Result>;
  seq: number;
}

let state: State;
let writeOffRequested: (customerId: string) => boolean = () => false;

/** The write-offs mock says whether a customer has one awaiting approval. */
export function readWriteOffsFrom(fn: (customerId: string) => boolean): void {
  writeOffRequested = fn;
}

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
/** Today in Nairobi (UTC+3 all year). */
const today = () => new Date(Date.now() + 3 * 3_600_000).toISOString().slice(0, 10);
function addDays(day: string, n: number): string {
  const d = new Date(`${day}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}
function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-0000000c${state.seq.toString(16).padStart(4, "0")}`;
}
const id = (code: string) => mockCustomer(code)!.id;

export function resetFinanceCollections(): void {
  state = {
    rows: [
      { code: "CUS-00142", overdue: "18900.00", oldest: 124 },
      { code: "CUS-00131", overdue: "9500.00", oldest: 21 },
      { code: "CUS-00118", overdue: "11400.00", oldest: 18 },
      { code: "CUS-00087", overdue: "3200.00", oldest: 8 },
    ],
    assignee: new Map(),
    promises: [],
    notes: [],
    keys: new Map(),
    seq: 0,
  };
  const finance = meOf("finance");
  const agent = meOf("agent");
  state.assignee.set(id("CUS-00142"), finance.user_id);
  state.assignee.set(id("CUS-00131"), agent.user_id);
  state.assignee.set(id("CUS-00118"), agent.user_id);
  const day = today();
  state.promises.push(
    {
      id: nextId(),
      customer_id: id("CUS-00131"),
      amount: "5000.00",
      paid: "0.00",
      promised_on: addDays(day, -9),
      due_on: addDays(day, -2),
      note: "Owner promised a bank transfer after the Kisumu tender payment",
      call_id: null,
      created_by_name: agent.display_name,
      created_at: `${addDays(day, -9)}T07:30:00Z`,
      broken_at: `${addDays(day, -1)}T03:00:00Z`,
      superseded: false,
    },
    {
      id: nextId(),
      customer_id: id("CUS-00118"),
      amount: "11400.00",
      paid: "0.00",
      promised_on: addDays(day, -1),
      due_on: addDays(day, 5),
      note: null,
      call_id: null,
      created_by_name: agent.display_name,
      created_at: `${addDays(day, -1)}T09:10:00Z`,
      broken_at: null,
      superseded: false,
    },
  );
  state.notes.push({
    id: nextId(),
    customer_id: id("CUS-00142"),
    body: "Dispensary closed; three demand letters returned. Owner not reachable since October.",
    suggests_write_off: true,
    call_id: null,
    created_by_name: finance.display_name,
    created_at: `${addDays(day, -3)}T10:00:00Z`,
  });
}

function statusOf(p: StoredPromise): Schemas["PromiseStatusDto"] {
  if (p.superseded) return "superseded";
  const paid = Number(p.paid) >= Number(p.amount);
  if (paid) return "kept";
  if (p.due_on < today()) return Number(p.paid) > 0 ? "partly_kept" : "broken";
  return "open";
}

const dto = ({ superseded: _, ...p }: StoredPromise): PromiseDto => ({
  ...p,
  status: statusOf({ ...p, superseded: _ }),
});

/** A customer's current promise (not replaced), for the worklist and the credit profile. */
export function currentPromise(customerId: string): PromiseDto | null {
  const p = [...state.promises]
    .reverse()
    .find((x) => x.customer_id === customerId && !x.superseded);
  return p ? dto(p) : null;
}
readPromisesFrom(currentPromise);

function who(request: Request): Me | null {
  const t = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === t);
  return p && !("error" in p.me) ? p.me : null;
}
const has = (me: Me, p: string) => me.organization_permissions.includes(p);
const collects = (me: Me) => has(me, "finance.collections");
const reads = (me: Me) => has(me, "finance.read") || has(me, "finance.manage");

function fail(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
): Result {
  return {
    status,
    body: {
      code,
      message,
      request_id: "mock-collections",
      details: fields.length ? { fields } : {},
    },
  };
}
const reply = (r: Result) => HttpResponse.json(r.body as object, { status: r.status });

async function withKey(request: Request, run: () => Promise<Result> | Result) {
  const key = request.headers.get("Idempotency-Key");
  if (!key)
    return reply(fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required"));
  const prior = state.keys.get(key);
  if (prior) return reply(prior);
  const r = await run();
  if (r.status < 500) state.keys.set(key, r);
  return reply(r);
}

function nameOf(userId: string | null | undefined): string | null {
  if (!userId) return null;
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === userId);
  return p?.name ?? "Someone";
}

function band(days: number): Schemas["OverdueBandDto"] {
  if (days <= 30) return "1_30";
  if (days <= 60) return "31_60";
  if (days <= 90) return "61_90";
  return "over_90";
}

function worklist(q: URLSearchParams): Schemas["WorklistPageDto"] {
  const items: Schemas["WorklistRowDto"][] = [];
  for (const r of state.rows) {
    const c = mockCustomer(r.code);
    if (!c) continue;
    const assignee = state.assignee.get(c.id) ?? null;
    const promise = currentPromise(c.id);
    if (q.get("assignee_id") && assignee !== q.get("assignee_id")) continue;
    if (q.get("branch_id") && c.home_branch_id !== q.get("branch_id")) continue;
    if (q.get("broken_only") === "true" && promise?.status !== "broken") continue;
    if (q.get("band") && band(r.oldest) !== q.get("band")) continue;
    items.push({
      customer_id: c.id,
      customer_code: c.code,
      customer_name: c.name,
      home_branch_id: c.home_branch_id ?? null,
      home_branch_name: c.home_branch_name ?? null,
      status: c.status,
      status_source: c.status_source,
      overdue: r.overdue,
      oldest_days: r.oldest,
      assignee_id: assignee,
      assignee_name: nameOf(assignee),
      last_call_at: lastCollectionCall(c.id),
      promise,
      write_off_requested: writeOffRequested(c.id),
    });
  }
  // Overdue amount × age, worst first.
  items.sort(
    (a, b) => Number(b.overdue) * (b.oldest_days ?? 0) - Number(a.overdue) * (a.oldest_days ?? 0),
  );
  return { items, total: items.length };
}

const BASE = "*/api/v1/finance/collections";

export const financeCollectionsHandlers = [
  http.get(BASE, ({ request }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!collects(me) && !reads(me))
      return reply(fail(403, "FORBIDDEN", "Your roles don't allow this."));
    return HttpResponse.json(worklist(new URL(request.url).searchParams));
  }),

  http.get("*/api/v1/finance/collectors", ({ request }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!collects(me) && !reads(me))
      return reply(fail(403, "FORBIDDEN", "Your roles don't allow this."));
    const items = new Map<string, string>();
    for (const p of personas)
      if (!("error" in p.me) && collects(p.me)) items.set(p.me.user_id, p.me.display_name);
    return HttpResponse.json({
      items: [...items]
        .map(([user_id, name]) => ({ user_id, name }))
        .sort((a, b) => a.name.localeCompare(b.name)),
    });
  }),

  http.put(`${BASE}/customers/:id/assignee`, async ({ request, params }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!collects(me)) return reply(fail(403, "FORBIDDEN", "finance.collections is required"));
    const c = mockCustomer(String(params.id));
    if (!c) return reply(fail(404, "NOT_FOUND", "customer not found"));
    const body = (await request.json()) as { assignee_id?: string | null };
    const to = body.assignee_id ?? null;
    if (to) {
      const p = personas.find((x) => !("error" in x.me) && x.me.user_id === to);
      if (!p || "error" in p.me || !collects(p.me))
        return reply(
          fail(422, "VALIDATION_FAILED", "Check the form", [
            { field: "assignee_id", message: "does not hold finance.collections" },
          ]),
        );
    }
    state.assignee.set(c.id, to);
    return HttpResponse.json({ customer_id: c.id, assignee_id: to, assignee_name: nameOf(to) });
  }),

  http.get(`${BASE}/customers/:id/promises`, ({ request, params }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!collects(me) && !reads(me))
      return reply(fail(403, "FORBIDDEN", "Your roles don't allow this."));
    const items = state.promises
      .filter((p) => p.customer_id === params.id)
      .map(dto)
      .reverse();
    return HttpResponse.json({ items });
  }),

  http.post(`${BASE}/customers/:id/promises`, ({ request, params }) =>
    withKey(request, async () => {
      const me = who(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      if (!collects(me)) return fail(403, "FORBIDDEN", "finance.collections is required");
      const c = mockCustomer(String(params.id));
      if (!c) return fail(404, "NOT_FOUND", "customer not found");
      const body = (await request.json()) as Schemas["PromiseRequest"];
      const errors: Array<{ field: string; message: string }> = [];
      if (!/^\d{1,12}(\.\d{1,2})?$/.test(body.amount ?? "") || Number(body.amount) <= 0)
        errors.push({ field: "amount", message: "must be above 0.00" });
      const day = today();
      if (!body.due_on || body.due_on < day || body.due_on > addDays(day, 30))
        errors.push({ field: "due_on", message: "must be today to 30 days ahead" });
      if (errors.length) return fail(422, "VALIDATION_FAILED", "Check the form", errors);
      for (const p of state.promises)
        if (p.customer_id === c.id && !p.superseded && statusOf(p) === "open") p.superseded = true;
      const p: StoredPromise = {
        id: nextId(),
        customer_id: c.id,
        amount: Number(body.amount).toFixed(2),
        paid: "0.00",
        promised_on: day,
        due_on: body.due_on,
        note: body.note?.trim() || null,
        call_id: body.call_id ?? null,
        created_by_name: me.display_name,
        created_at: new Date().toISOString(),
        broken_at: null,
        superseded: false,
      };
      state.promises.push(p);
      return { status: 201, body: dto(p) };
    }),
  ),

  http.get(`${BASE}/customers/:id/notes`, ({ request, params }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!collects(me) && !reads(me))
      return reply(fail(403, "FORBIDDEN", "Your roles don't allow this."));
    const items = state.notes.filter((n) => n.customer_id === params.id).reverse();
    return HttpResponse.json({ items });
  }),

  http.post(`${BASE}/customers/:id/notes`, ({ request, params }) =>
    withKey(request, async () => {
      const me = who(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      if (!collects(me)) return fail(403, "FORBIDDEN", "finance.collections is required");
      const c = mockCustomer(String(params.id));
      if (!c) return fail(404, "NOT_FOUND", "customer not found");
      const body = (await request.json()) as Schemas["NoteRequest"];
      if (!body.body?.trim())
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "body", message: "is required" },
        ]);
      const n: Note = {
        id: nextId(),
        customer_id: c.id,
        body: body.body.trim(),
        suggests_write_off: !!body.suggests_write_off,
        call_id: body.call_id ?? null,
        created_by_name: me.display_name,
        created_at: new Date().toISOString(),
      };
      state.notes.push(n);
      return { status: 201, body: n };
    }),
  ),
];
resetFinanceCollections();
