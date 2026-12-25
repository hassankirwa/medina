//! Balance holds in the mock (finance F3): an order's money, "Use balance" (the branch's own
//! money is held at once; another branch's waits for a Balance approver), confirm and release,
//! and the holds list. Money lives in the payment checker mock's customer money.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomers } from "./customers";
import { moneyOf } from "./paymentChecker";
import { orderPersona, salesOrderRecords, type StoredOrder } from "./salesOrders";

type Hold = Schemas["BalanceHoldDto"];
type OrderBalance = Schemas["OrderBalanceDto"];

let holds: Hold[] = [];

export function resetBalanceHolds(): void {
  holds = [];
}

const cents = (s: string | null | undefined) => Math.round(Number(s ?? 0) * 100);
const text = (c: number) => (c / 100).toFixed(2);

function fail(status: number, code: string, message: string, fields?: Record<string, string>) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-balance-holds",
      details: fields
        ? { fields: Object.entries(fields).map(([field, m]) => ({ field, message: m })) }
        : {},
    },
    { status },
  );
}

const at = (me: Me, site: string, perm: string) =>
  me.branches.some((b) => b.branch.id === site && b.permissions.includes(perm));

const live = (h: Hold) => h.status === "awaiting_approval" || h.status === "held";

/** The order's value still to invoice, VAT at 16% (the mock invoices nothing). */
function uninvoiced(o: StoredOrder): number {
  if (o.status === "draft" || o.status === "cancelled") return 0;
  const net = o.lines.reduce(
    (n, l) => n + cents(l.unit_price) * (l.quantity - l.cancelled_quantity),
    0,
  );
  return Math.round(net * 1.16);
}

/** The customer's money with what holds set aside taken off each credit. */
function money(customerId: string): Schemas["CustomerMoneyDto"] {
  const m = moneyOf(customerId);
  let available = 0;
  let held = 0;
  let waiting = 0;
  const credits = m.credits.map((c) => {
    const h = holds
      .filter((x) => live(x) && x.source_line_id === c.line_id)
      .reduce((n, x) => n + cents(x.remaining), 0);
    held += h;
    if (c.confirmation === "waiting") waiting += cents(c.open) - h;
    else available += cents(c.open) - h;
    return { ...c, held: text(h) };
  });
  return {
    ...m,
    credits,
    available: text(available),
    held: text(held),
    waiting: text(waiting),
  };
}

function balanceOf(o: StoredOrder): OrderBalance {
  const own = holds.filter((h) => h.order_id === o.id);
  const held = own.filter(live).reduce((n, h) => n + cents(h.remaining), 0);
  const value = uninvoiced(o);
  return {
    order_id: o.id,
    order_code: o.reference,
    customer_id: o.customer_id,
    site_id: o.site_id,
    status: o.status,
    hold_over: false,
    uninvoiced: text(value),
    held: text(held),
    still_to_pay: text(Math.max(0, value - held)),
    overdue: [],
    money: money(o.customer_id),
    holds: own,
  };
}

const order = (id: unknown) => salesOrderRecords().find((o) => o.id === id) ?? null;

export const balanceHoldHandlers = [
  http.get("/api/v1/sales-orders/:orderId/balance", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const o = order(params.orderId);
    if (!o) return fail(404, "NOT_FOUND", "sales order not found");
    return HttpResponse.json(balanceOf(o));
  }),

  http.post("/api/v1/sales-orders/:orderId/balance-holds", async ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const o = order(params.orderId);
    if (!o) return fail(404, "NOT_FOUND", "sales order not found");
    if (!at(me, o.site_id, "customers.balance.use"))
      return fail(403, "FORBIDDEN", "missing permission customers.balance.use");
    const body = (await request.json()) as Schemas["UseBalanceRequest"];
    const want = cents(body.amount);
    if (!want) return fail(422, "VALIDATION_FAILED", "invalid", { amount: "is required" });
    if (!body.agreed_by?.trim())
      return fail(422, "VALIDATION_FAILED", "invalid", { agreed_by: "is required" });
    const b = balanceOf(o);
    if (want > cents(b.still_to_pay))
      return fail(422, "VALIDATION_FAILED", "invalid", {
        amount: `is more than the order still to pay (KES ${b.still_to_pay})`,
      });
    const credits = b.money.credits
      .filter((c) => c.confirmation !== "waiting" && cents(c.open) > cents(c.held))
      .sort((x, y) => Number(x.branch_id !== o.site_id) - Number(y.branch_id !== o.site_id));
    let left = want;
    const made: Hold[] = [];
    const customer = mockCustomers().find((c) => c.id === o.customer_id);
    for (const c of credits) {
      if (!left) break;
      const take = Math.min(left, cents(c.open) - cents(c.held));
      left -= take;
      const cross = c.branch_id !== o.site_id;
      made.push({
        id: crypto.randomUUID(),
        customer_id: o.customer_id,
        customer_name: customer?.name ?? "Customer",
        order_id: o.id,
        order_code: o.reference,
        source_line_id: c.line_id,
        source_document: c.document,
        source_date: c.date,
        amount: text(take),
        applied: "0.00",
        released: "0.00",
        remaining: text(take),
        status: cross ? "awaiting_approval" : "held",
        receiving_branch_id: c.branch_id ?? null,
        receiving_branch_name: c.branch_name ?? null,
        selling_branch_id: o.site_id,
        selling_branch_name: me.branches.find((x) => x.branch.id === o.site_id)?.branch.name ?? "",
        cross_branch: cross,
        overdue: false,
        request_reason: null,
        agreed_by: body.agreed_by.trim(),
        requested_by_id: me.user_id,
        requested_by_name: me.display_name,
        requested_at: new Date().toISOString(),
        approved_by_id: null,
        approved_by_name: null,
        approved_at: null,
        self_approved: null,
        released_by_name: null,
        released_at: null,
        release_reason: null,
        uses: [],
        version: 1,
      });
    }
    if (left)
      return fail(
        409,
        "NOT_ENOUGH_BALANCE",
        `the customer has KES ${b.money.available} confirmed and free`,
      );
    holds.push(...made);
    return HttpResponse.json(balanceOf(o));
  }),

  http.get("/api/v1/balance-holds", ({ request }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const q = new URL(request.url).searchParams;
    const customer = q.get("customer_id");
    const ord = q.get("order_id");
    return HttpResponse.json(
      holds.filter(
        (h) => (!customer || h.customer_id === customer) && (!ord || h.order_id === ord),
      ),
    );
  }),

  http.get("/api/v1/balance-holds/:holdId", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const h = holds.find((x) => x.id === params.holdId);
    return h ? HttpResponse.json(h) : fail(404, "NOT_FOUND", "balance hold not found");
  }),

  http.post("/api/v1/balance-holds/:holdId/confirm", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const h = holds.find((x) => x.id === params.holdId);
    if (!h) return fail(404, "NOT_FOUND", "balance hold not found");
    if (!at(me, h.selling_branch_id, "customers.balance.approve"))
      return fail(403, "FORBIDDEN", "missing permission customers.balance.approve");
    if (h.status !== "awaiting_approval")
      return fail(409, "INVALID_STATE", "the hold is not waiting");
    Object.assign(h, {
      status: "held",
      approved_by_id: me.user_id,
      approved_by_name: me.display_name,
      approved_at: new Date().toISOString(),
      self_approved: h.requested_by_id === me.user_id,
      version: h.version + 1,
    });
    return HttpResponse.json(h);
  }),

  http.post("/api/v1/balance-holds/:holdId/release", async ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const h = holds.find((x) => x.id === params.holdId);
    if (!h) return fail(404, "NOT_FOUND", "balance hold not found");
    const body = (await request.json()) as Schemas["ReleaseHoldRequest"];
    if (!body.reason?.trim())
      return fail(422, "VALIDATION_FAILED", "invalid", { reason: "is required" });
    if (!live(h)) return fail(409, "INVALID_STATE", `the hold is ${h.status}`);
    Object.assign(h, {
      status: cents(h.applied) > 0 ? "applied" : "released",
      released: h.remaining,
      remaining: "0.00",
      released_by_name: me.display_name,
      released_at: new Date().toISOString(),
      release_reason: body.reason.trim(),
      version: h.version + 1,
    });
    return HttpResponse.json(h);
  }),
];
