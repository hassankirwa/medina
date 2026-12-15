//! Mock telesales API (plan `sales-orders` phase 4): call records (one in progress per agent,
//! ended by their agent, an order of the same customer linked), callbacks (schedule,
//! reschedule, start, complete with the next one, cancel) and the call desk. Seeded for the
//! telesales agent (Amina Yusuf) at Nairobi HQ: an overdue callback, one due now, one later
//! today and one next week, and three earlier calls. All synthetic.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { customerRecord } from "./customers";
import { branches, personas } from "./personas";
import { orderRef } from "./salesOrders";

type CallDto = Schemas["CallDto"];
type CallbackDto = Schemas["CallbackDto"];

interface State {
  calls: CallDto[];
  callbacks: CallbackDto[];
  next: number;
  keys: Map<string, { status: number; body: unknown }>;
}

const MANAGE = "sales.callback.manage";
const user = (id: string) => `00000000-0000-4000-8000-0000000000${id}`;
const AGENT = user("a1");
const customerId = (n: number) => `c2000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
let db: State | null = null;
let seq = 0;
const nextId = () => `60000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;

export function resetTelesales(): void {
  db = null;
  seq = 0;
}

const reference = (n: number) => `CALL-${String(n).padStart(5, "0")}`;
const iso = (offsetMs: number) => new Date(Date.now() + offsetMs).toISOString();
const MIN = 60_000;

function nameOf(id: string): string {
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === id);
  return p?.name ?? "Someone";
}

function persona(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const worksAt = (me: Me, site: string) =>
  me.branches.some((b) => b.branch.id === site && b.permissions.includes(MANAGE));
const visible = (me: Me) =>
  me.branches.filter((b) => b.permissions.includes(MANAGE)).map((b) => b.branch.id);

type Result = { status: number; body: unknown };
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
      request_id: `mock-${Math.random().toString(16).slice(2, 10)}`,
      details: fields.length ? { fields } : {},
    },
  };
}
const reply = (r: Result) => HttpResponse.json(r.body as object, { status: r.status });

async function withKey(request: Request, run: () => Promise<Result> | Result) {
  const key = request.headers.get("Idempotency-Key");
  if (!key) return reply(fail(422, "VALIDATION_FAILED", "Idempotency-Key is required"));
  const s = state();
  const scoped = `${new URL(request.url).pathname}:${key}`;
  const prior = s.keys.get(scoped);
  if (prior) return reply(prior);
  const res = await run();
  if (res.status < 500) s.keys.set(scoped, res);
  return reply(res);
}

function state(): State {
  if (db) return db;
  db = { calls: [], callbacks: [], next: 1, keys: new Map() };
  const s = db;
  const cb = (n: number, dueOffset: number, reason: string): CallbackDto => {
    const c = customerRecord(customerId(n));
    return {
      id: nextId(),
      site_id: branches.main.id,
      customer_id: customerId(n),
      customer_code: c?.code ?? `CUS-${String(n).padStart(5, "0")}`,
      customer_name: c?.name ?? "Customer",
      purpose: "sales",
      assignee_id: AGENT,
      assignee_name: nameOf(AGENT),
      due_at: iso(dueOffset),
      reason,
      status: "open",
      outcome: null,
      source_call_id: null,
      completed_call_id: null,
      next_callback_id: null,
      created_by_name: nameOf(AGENT),
      created_at: iso(-86_400_000),
      closed_by_name: null,
      closed_at: null,
      version: 1,
    };
  };
  s.callbacks.push(
    cb(118, -90 * MIN, "Confirm Mtwapa delivery days"),
    cb(87, -5 * MIN, "Price enquiry follow-up"),
    cb(131, 3 * 60 * MIN, "Account on hold · explain"),
    cb(87, 7 * 86_400_000, "Stock availability"),
    // The rest of the day's list (design U1): the call desk's sample.
    cb(156, 40 * MIN, "Follow up order"),
    cb(118, 70 * MIN, "Quotation follow-up"),
    cb(87, 2 * 60 * MIN, "Order status"),
    cb(156, 4 * 60 * MIN, "Order confirmation"),
    cb(118, 5 * 60 * MIN, "Reorder"),
    cb(87, 26 * 60 * MIN, "Price enquiry"),
  );
  // "Later today" must stay today: near midnight it becomes upcoming, which the desk shows too.
  const call = (
    n: number,
    startOffset: number,
    direction: CallDto["direction"],
    outcome: CallDto["outcome"],
    duration: number,
  ): CallDto => {
    const c = customerRecord(customerId(n));
    const number = s.next++;
    return {
      id: nextId(),
      reference: reference(number),
      site_id: branches.main.id,
      customer_id: customerId(n),
      customer_code: c?.code ?? "",
      customer_name: c?.name ?? "Customer",
      purpose: "sales",
      direction,
      phone: "0700 000 412",
      agent_id: AGENT,
      agent_name: nameOf(AGENT),
      started_at: iso(startOffset),
      ended_at: iso(startOffset + duration * 1000),
      duration_seconds: duration,
      status: "ended",
      outcome,
      notes: null,
      order_id: null,
      order_reference: null,
      callback_id: null,
      version: 2,
    };
  };
  s.calls.push(
    call(87, -26 * 3_600_000, "outbound", "callback_scheduled", 123),
    call(131, -60 * MIN, "outbound", "no_answer", 0),
    call(118, -30 * MIN, "inbound", "information", 70),
  );
  return s;
}

/** The calls linked to an order (ended with it), oldest first, for the sales orders mock. */
export function callsForOrder(orderId: string): Schemas["OrderCallDto"][] {
  const s = state();
  return s.calls
    .filter((c) => c.order_id === orderId)
    .sort((a, b) => a.started_at.localeCompare(b.started_at))
    .map((c) => ({
      id: c.id,
      reference: c.reference,
      direction: c.direction,
      status: c.status,
      outcome: c.outcome ?? null,
      phone: c.phone ?? null,
      agent_id: c.agent_id,
      agent_name: c.agent_name,
      started_at: c.started_at,
      callback_id: c.callback_id ?? null,
      callback_reason: c.callback_id
        ? (s.callbacks.find((b) => b.id === c.callback_id)?.reason ?? null)
        : null,
    }));
}

const numberOf = (c: CallDto) => Number(c.reference.slice(5));
const newestFirst = (a: CallDto, b: CallDto) => numberOf(b) - numberOf(a);
const openCb = (c: CallbackDto) => c.status === "open" || c.status === "in_progress";

// Collection calls and callbacks (finance phase 8.5): any collector, at the customer's branch.
const collects = (me: Me) => me.organization_permissions.includes("finance.collections");
const mayWork = (me: Me, site: string, purpose: string | null | undefined) =>
  purpose === "collections" ? collects(me) : worksAt(me, site);

function findCall(me: Me, id: unknown): CallDto | null {
  const c = state().calls.find((x) => x.id === id);
  return c && mayWork(me, c.site_id, c.purpose) ? c : null;
}
function findCallback(me: Me, id: unknown): CallbackDto | null {
  const c = state().callbacks.find((x) => x.id === id);
  return c && mayWork(me, c.site_id, c.purpose) ? c : null;
}

/** When the customer's latest collection call started, for the collections worklist. */
export function lastCollectionCall(customerId: string): string | null {
  const calls = state().calls.filter(
    (c) => c.customer_id === customerId && c.purpose === "collections",
  );
  return (
    calls
      .map((c) => c.started_at)
      .sort()
      .at(-1) ?? null
  );
}

function dueCheck(due: unknown, field = "due_at"): Result | null {
  const t = typeof due === "string" ? Date.parse(due) : NaN;
  if (Number.isNaN(t))
    return fail(422, "VALIDATION_FAILED", "Check the form", [
      { field, message: "must be a date and time" },
    ]);
  if (t < Date.now() - 5 * MIN)
    return fail(422, "VALIDATION_FAILED", "Check the form", [{ field, message: "is in the past" }]);
  return null;
}

function newCallback(
  me: Me,
  body: {
    site_id: string;
    customer_id: string;
    due_at: string;
    reason: string;
    purpose?: "sales" | "collections" | null;
  },
  sourceCall: string | null,
): CallbackDto {
  const c = customerRecord(body.customer_id);
  return {
    id: nextId(),
    site_id: body.site_id,
    customer_id: body.customer_id,
    customer_code: c?.code ?? "",
    customer_name: c?.name ?? "Customer",
    purpose: body.purpose ?? "sales",
    assignee_id: me.user_id,
    assignee_name: nameOf(me.user_id),
    due_at: new Date(body.due_at).toISOString(),
    reason: body.reason.trim(),
    status: "open",
    outcome: null,
    source_call_id: sourceCall,
    completed_call_id: null,
    next_callback_id: null,
    created_by_name: nameOf(me.user_id),
    created_at: new Date().toISOString(),
    closed_by_name: null,
    closed_at: null,
    version: 1,
  };
}

const CALLS = "*/api/v1/calls";
const CALLBACKS = "*/api/v1/callbacks";

export const telesalesHandlers = [
  http.get("*/api/v1/telesales/desk", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const sites = visible(me);
    if (!sites.length)
      return reply(fail(403, "FORBIDDEN", "calls need sales.callback.manage at a site"));
    const s = state();
    const now = Date.now();
    const end = new Date();
    end.setHours(24, 0, 0, 0);
    const mine = s.callbacks
      .filter((c) => c.assignee_id === me.user_id && openCb(c) && sites.includes(c.site_id))
      .sort((a, b) => Date.parse(a.due_at) - Date.parse(b.due_at));
    const w = 15 * MIN;
    const calls = s.calls
      .filter((c) => c.agent_id === me.user_id && sites.includes(c.site_id))
      .sort(newestFirst);
    const body: Schemas["DeskDto"] = {
      site_id: sites[0] ?? "",
      now: new Date(now).toISOString(),
      overdue: mine.filter((c) => Date.parse(c.due_at) < now - w),
      due_now: mine.filter((c) => Math.abs(Date.parse(c.due_at) - now) <= w),
      later_today: mine.filter(
        (c) => Date.parse(c.due_at) > now + w && Date.parse(c.due_at) < end.getTime(),
      ),
      upcoming: mine.filter((c) => Date.parse(c.due_at) >= end.getTime()).slice(0, 20),
      open_call: calls.find((c) => c.status === "in_progress") ?? null,
      recent_calls: calls.filter((c) => c.status === "ended").slice(0, 10),
    };
    return HttpResponse.json(body);
  }),

  http.get(CALLS, ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const sites = visible(me);
    if (!sites.length)
      return reply(fail(403, "FORBIDDEN", "calls need sales.callback.manage at a site"));
    const url = new URL(request.url);
    const customer = url.searchParams.get("customer_id");
    const mine = url.searchParams.get("mine") === "true";
    const limit = Number(url.searchParams.get("limit") ?? 50);
    const items = state()
      .calls.filter(
        (c) =>
          sites.includes(c.site_id) &&
          (!customer || c.customer_id === customer) &&
          (!mine || c.agent_id === me.user_id),
      )
      .sort(newestFirst)
      .slice(0, limit);
    return HttpResponse.json({ items, next_before: null } satisfies Schemas["CallPage"]);
  }),

  http.post(CALLS, ({ request }) =>
    withKey(request, async () => {
      const me = persona(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      const body = (await request.json()) as Schemas["StartCallRequest"];
      if (!mayWork(me, body.site_id, body.purpose))
        return fail(403, "FORBIDDEN", "calls need sales.callback.manage at the site");
      const cust = customerRecord(body.customer_id);
      if (!cust) return fail(404, "NOT_FOUND", "customer not found");
      const s = state();
      if (s.calls.some((c) => c.agent_id === me.user_id && c.status === "in_progress"))
        return fail(422, "CALL_IN_PROGRESS", "you are already on a call: end it first");
      const call: CallDto = {
        id: nextId(),
        reference: reference(s.next++),
        site_id: body.site_id,
        customer_id: cust.id,
        customer_code: cust.code,
        customer_name: cust.name,
        purpose: body.purpose ?? "sales",
        direction: body.direction,
        phone: body.phone?.trim() || null,
        agent_id: me.user_id,
        agent_name: nameOf(me.user_id),
        started_at: body.started_at ?? new Date().toISOString(),
        ended_at: null,
        duration_seconds: null,
        status: "in_progress",
        outcome: null,
        notes: null,
        order_id: null,
        order_reference: null,
        callback_id: body.callback_id ?? null,
        version: 1,
      };
      s.calls.push(call);
      return { status: 201, body: call };
    }),
  ),

  http.get(`${CALLS}/:id`, ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const c = findCall(me, params.id);
    return c ? HttpResponse.json(c) : reply(fail(404, "NOT_FOUND", "call not found"));
  }),

  http.post(`${CALLS}/:id/end`, ({ request, params }) =>
    withKey(request, async () => {
      const me = persona(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      const c = findCall(me, params.id);
      if (!c) return fail(404, "NOT_FOUND", "call not found");
      if (c.agent_id !== me.user_id)
        return fail(403, "FORBIDDEN", "only the agent on the call ends it");
      const body = (await request.json()) as Schemas["EndCallRequest"];
      if (c.status !== "in_progress") return fail(409, "INVALID_STATE", `${c.reference} has ended`);
      if (body.expected_version !== c.version)
        return fail(409, "VERSION_CONFLICT", "the record was changed by someone else");
      if (body.outcome === "order_taken" && !body.order_id)
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "order_id", message: "is required when an order was taken" },
        ]);
      const order = body.order_id ? orderRef(body.order_id) : null;
      if (body.order_id && (!order || order.customer_id !== c.customer_id))
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "order_id", message: "is an order of another customer" },
        ]);
      const now = Date.now();
      Object.assign(c, {
        status: "ended",
        ended_at: new Date(now).toISOString(),
        duration_seconds:
          body.duration_seconds ??
          Math.min(14_400, Math.max(0, Math.floor((now - Date.parse(c.started_at)) / 1000))),
        outcome: body.outcome,
        notes: body.notes?.trim() || null,
        order_id: body.order_id ?? null,
        order_reference: order?.reference ?? null,
        version: c.version + 1,
      } satisfies Partial<CallDto>);
      return { status: 200, body: { ...c } };
    }),
  ),

  http.get(CALLBACKS, ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const sites = visible(me);
    if (!sites.length)
      return reply(fail(403, "FORBIDDEN", "callbacks need sales.callback.manage at a site"));
    const url = new URL(request.url);
    const customer = url.searchParams.get("customer_id");
    const mine = url.searchParams.get("mine") === "true";
    const st = url.searchParams.get("state");
    const limit = Number(url.searchParams.get("limit") ?? 100);
    const items = state()
      .callbacks.filter(
        (c) =>
          sites.includes(c.site_id) &&
          (!customer || c.customer_id === customer) &&
          (!mine || c.assignee_id === me.user_id) &&
          (st === "open" ? openCb(c) : st === "closed" ? !openCb(c) : true),
      )
      .sort((a, b) =>
        openCb(a) !== openCb(b)
          ? openCb(a)
            ? -1
            : 1
          : openCb(a)
            ? Date.parse(a.due_at) - Date.parse(b.due_at)
            : Date.parse(b.closed_at ?? "") - Date.parse(a.closed_at ?? ""),
      )
      .slice(0, limit);
    return HttpResponse.json({ items } satisfies Schemas["CallbackList"]);
  }),

  http.post(CALLBACKS, ({ request }) =>
    withKey(request, async () => {
      const me = persona(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      const body = (await request.json()) as Schemas["CallbackRequest"];
      if (!mayWork(me, body.site_id, body.purpose))
        return fail(403, "FORBIDDEN", "callbacks need sales.callback.manage at the site");
      if (!customerRecord(body.customer_id)) return fail(404, "NOT_FOUND", "customer not found");
      const bad = dueCheck(body.due_at);
      if (bad) return bad;
      if (!body.reason?.trim())
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "reason", message: "is required" },
        ]);
      const cb = newCallback(me, body, body.call_id ?? null);
      state().callbacks.push(cb);
      return { status: 201, body: cb };
    }),
  ),

  http.get(`${CALLBACKS}/:id`, ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const c = findCallback(me, params.id);
    return c ? HttpResponse.json(c) : reply(fail(404, "NOT_FOUND", "callback not found"));
  }),

  http.put(`${CALLBACKS}/:id`, ({ request, params }) =>
    withKey(request, async () => {
      const me = persona(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      const c = findCallback(me, params.id);
      if (!c) return fail(404, "NOT_FOUND", "callback not found");
      const body = (await request.json()) as Schemas["ChangeCallbackRequest"];
      if (!openCb(c)) return fail(409, "INVALID_STATE", `the callback is ${c.status}`);
      if (body.expected_version !== c.version)
        return fail(409, "VERSION_CONFLICT", "the record was changed by someone else");
      const bad = dueCheck(body.due_at);
      if (bad) return bad;
      Object.assign(c, {
        due_at: new Date(body.due_at).toISOString(),
        reason: body.reason.trim(),
        version: c.version + 1,
      });
      return { status: 200, body: { ...c } };
    }),
  ),

  http.post(`${CALLBACKS}/:id/:step`, ({ request, params }) =>
    withKey(request, async () => {
      const me = persona(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      const c = findCallback(me, params.id);
      if (!c) return fail(404, "NOT_FOUND", "callback not found");
      const body = (await request.json()) as {
        expected_version: number;
        outcome?: string;
        reason?: string;
        call_id?: string | null;
        next?: Schemas["NextCallbackRequest"] | null;
      };
      if (!openCb(c)) return fail(409, "INVALID_STATE", `the callback is ${c.status}`);
      if (body.expected_version !== c.version)
        return fail(409, "VERSION_CONFLICT", "the record was changed by someone else");
      const closed = { closed_by_name: nameOf(me.user_id), closed_at: new Date().toISOString() };
      if (params.step === "start") {
        if (c.status !== "open") return fail(409, "INVALID_STATE", "already in progress");
        Object.assign(c, { status: "in_progress", version: c.version + 1 });
      } else if (params.step === "complete") {
        if (!body.outcome?.trim())
          return fail(422, "VALIDATION_FAILED", "Check the form", [
            { field: "outcome", message: "is required" },
          ]);
        let next: CallbackDto | null = null;
        if (body.next) {
          const bad = dueCheck(body.next.due_at, "next.due_at");
          if (bad) return bad;
          next = newCallback(
            me,
            {
              site_id: c.site_id,
              customer_id: c.customer_id,
              due_at: body.next.due_at,
              reason: body.next.reason,
            },
            body.call_id ?? null,
          );
          state().callbacks.push(next);
        }
        Object.assign(c, {
          status: "completed",
          outcome: body.outcome.trim(),
          completed_call_id: body.call_id ?? null,
          next_callback_id: next?.id ?? null,
          ...closed,
          version: c.version + 1,
        });
      } else if (params.step === "cancel") {
        if (!body.reason?.trim())
          return fail(422, "VALIDATION_FAILED", "Check the form", [
            { field: "reason", message: "is required" },
          ]);
        Object.assign(c, {
          status: "cancelled",
          outcome: body.reason.trim(),
          ...closed,
          version: c.version + 1,
        });
      } else return fail(404, "NOT_FOUND", "no such step");
      return { status: 200, body: { ...c } };
    }),
  ),
];
