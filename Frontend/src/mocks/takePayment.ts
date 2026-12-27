//! Take payment and payment on delivery in the mock (finance F4): pay an order in one step
//! (balance, M-Pesa codes, cash; change given back or kept), undo a receipt, the order's
//! payment and releases, M-Pesa payments waiting for their order, the driver's private link
//! and page, a run's cash and finance's day list. Every order is on cash terms here; what is
//! due is the order's value with 16% VAT less what was taken.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { customerRecord } from "./customers";
import { orderPersona, salesOrderRecords, type StoredOrder } from "./salesOrders";
import { warehouseState } from "./warehouse";
import { branches } from "./personas";

type Taking = Schemas["PaymentTakingDto"];
type Line = Schemas["PaymentTakingLineDto"];
type Release = Schemas["PaymentReleaseDto"];

interface Waiting {
  receipt_id: string;
  code: string;
  amount: string;
  branch_id: string;
  payer_name: string | null;
  received_at: string;
}

interface Collected {
  run_id: string;
  stop_no: number;
  order_number: number;
  customer_name: string;
  expected: string;
  method: string;
  amount: string;
  code: string | null;
}

let takings: Taking[] = [];
let releases: Release[] = [];
let waiting: Waiting[] = [];
let links = new Map<string, string>();
let collected: Collected[] = [];
let seq = 0;

const minutesAgo = (m: number) => new Date(Date.now() - m * 60_000).toISOString();

export function resetTakePayment(): void {
  takings = [];
  releases = [];
  links = new Map();
  collected = [];
  seq = 0;
  waiting = [
    {
      receipt_id: "5a000000-0000-4000-8000-000000000001",
      code: "TLK4MPESA1",
      amount: "440.80",
      branch_id: branches.main.id,
      payer_name: "JANE WANJIKU",
      received_at: minutesAgo(1),
    },
    {
      receipt_id: "5a000000-0000-4000-8000-000000000002",
      code: "TLK4MPESA2",
      amount: "1250.00",
      branch_id: branches.main.id,
      payer_name: "PETER KAMAU",
      received_at: minutesAgo(7),
    },
  ];
}

resetTakePayment();

/** Seeds a waiting M-Pesa payment (tests). */
export function addWaitingPayment(w: Omit<Waiting, "receipt_id" | "received_at">): string {
  const receipt_id = crypto.randomUUID();
  waiting.push({ ...w, receipt_id, received_at: minutesAgo(0) });
  return receipt_id;
}

/** Makes a driver link for a run (tests). */
export function addDriverLink(runId: string, token: string = crypto.randomUUID()): string {
  links.set(token, runId);
  return token;
}

const cents = (s: string | null | undefined) => Math.round(Number(s ?? 0) * 100);
const text = (c: number) => (c / 100).toFixed(2);

function fail(status: number, code: string, message: string, fields?: Record<string, string>) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-take-payment",
      details: fields
        ? { fields: Object.entries(fields).map(([field, m]) => ({ field, message: m })) }
        : {},
    },
    { status },
  );
}

const at = (me: Me, site: string, perm: string) =>
  me.branches.some((b) => b.branch.id === site && b.permissions.includes(perm));
const finance = (me: Me) =>
  me.organization_permissions.includes("finance.read") ||
  me.organization_permissions.includes("finance.manage");
const branchName = (id: string) =>
  Object.values(branches).find((b) => b.id === id)?.name ?? "Branch";

const order = (id: unknown) => salesOrderRecords().find((o) => o.id === id) ?? null;

function value(o: StoredOrder): number {
  if (o.status === "draft" || o.status === "cancelled") return 0;
  const net = o.lines.reduce(
    (n, l) => n + cents(l.unit_price) * (l.quantity - l.cancelled_quantity),
    0,
  );
  return Math.round(net * 1.16);
}

/** What the order still has to pay, in cents. */
export function dueOf(o: StoredOrder): number {
  const paid = takings
    .filter((t) => t.order_id === o.id && t.status === "taken")
    .reduce((n, t) => n + paidIn(t), 0);
  return Math.max(0, value(o) - paid);
}

/** What a receipt put towards its order. */
function paidIn(t: Taking): number {
  return t.lines.reduce((n, l) => n + cents(l.held), 0);
}

const releasedKinds = (orderId: string) =>
  releases.filter((r) => r.order_id === orderId).map((r) => r.kind);

function paymentOf(o: StoredOrder): Schemas["OrderPaymentDto"] {
  const due = dueOf(o);
  return {
    order_id: o.id,
    order_number: o.number,
    customer_id: o.customer_id,
    customer_name: o.customer_name,
    cash_terms: true,
    due: text(due),
    paid: due === 0 && value(o) > 0,
    releases: releasedKinds(o.id),
  };
}

function newTaking(o: StoredOrder, me: Me, due: number, lines: Line[], change = 0, kept = 0) {
  seq += 1;
  const t: Taking = {
    id: crypto.randomUUID(),
    reference: `PT-MAIN-${String(seq).padStart(6, "0")}`,
    order_id: o.id,
    order_number: o.number,
    customer_id: o.customer_id,
    customer_name: o.customer_name,
    branch_id: o.site_id,
    branch_name: branchName(o.site_id),
    due: text(due),
    change_given: text(change),
    on_account: text(kept),
    lines,
    status: "taken",
    taken_at: new Date().toISOString(),
    taken_by: me.user_id,
    taken_by_name: me.display_name,
    undo_reason: null,
    undone_at: null,
    undone_by_name: null,
    version: 1,
  };
  takings.unshift(t);
  return t;
}

/** Records the driver's collection at a stop (the dispatch mock calls this). */
export function noteCollected(
  runId: string,
  stopNo: number,
  orderId: string | null | undefined,
  c: Schemas["CollectedRequest"],
  me: Me,
): void {
  const o = order(orderId);
  if (!o) return;
  const due = dueOf(o);
  const got = cents(c.amount);
  collected.push({
    run_id: runId,
    stop_no: stopNo,
    order_number: o.number,
    customer_name: o.customer_name,
    expected: text(due),
    method: c.method,
    amount: text(got),
    code: c.code ?? null,
  });
  newTaking(o, me, due, [
    {
      line_no: 1,
      method: c.method,
      amount: text(got),
      held: text(Math.min(got, due)),
      payment_code: c.code ?? null,
      payment_id: null,
      reference: c.code ?? null,
      tendered: null,
    },
  ]);
}

function runCash(runId: string): Schemas["RunCashDto"] | null {
  const r = warehouseState().runs.find((x) => x.id === runId);
  if (!r) return null;
  const mine = collected.filter((c) => c.run_id === runId);
  const sum = (f: (c: Collected) => boolean) =>
    mine.filter(f).reduce((n, c) => n + cents(c.amount), 0);
  const expected = mine.reduce((n, c) => n + cents(c.expected), 0);
  const got = sum(() => true);
  return {
    run_id: r.id,
    run_code: `DR-${String(r.number).padStart(5, "0")}`,
    run_date: r.run_date,
    branch_name: branchName(r.site_id),
    driver: r.driver ?? null,
    status: r.status,
    expected: text(expected),
    collected_cash: text(sum((c) => c.method === "cash")),
    collected_mpesa: text(sum((c) => c.method === "mpesa")),
    difference: text(got - expected),
    short: got < expected,
    stops: mine.map((c) => ({
      stop_no: c.stop_no,
      order_number: c.order_number,
      customer_name: c.customer_name,
      expected: c.expected,
      method: c.method,
      amount: c.amount,
      code: c.code,
    })),
  };
}

function waitingDto(w: Waiting): Schemas["WaitingPaymentDto"] {
  const minutes = Math.floor((Date.now() - Date.parse(w.received_at)) / 60_000);
  const candidates = salesOrderRecords()
    .filter((o) => o.site_id === w.branch_id && dueOf(o) > 0)
    .map((o) => ({
      order_id: o.id,
      order_number: o.number,
      customer_name: o.customer_name,
      due: text(dueOf(o)),
      exact: dueOf(o) === cents(w.amount),
    }))
    .sort((a, b) => Number(b.exact) - Number(a.exact))
    .slice(0, 5);
  const exact = candidates.filter((c) => c.exact);
  return {
    receipt_id: w.receipt_id,
    amount: w.amount,
    branch_id: w.branch_id,
    branch_name: branchName(w.branch_id),
    payer_name: w.payer_name,
    received_at: w.received_at,
    minutes_waiting: minutes,
    alert: minutes >= 5 ? "escalated" : minutes >= 2 ? "repeat" : "new",
    candidates,
    one_click: exact.length === 1 ? exact[0]!.order_id : null,
    needs_customer_code: exact.length > 1,
  };
}

const today = () => new Date().toISOString().slice(0, 10);

export const takePaymentHandlers = [
  http.get("*/api/v1/sales-orders/:orderId/payment", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const o = order(params.orderId);
    return o ? HttpResponse.json(paymentOf(o)) : fail(404, "NOT_FOUND", "sales order not found");
  }),

  http.get("*/api/v1/sales-orders/:orderId/payment-takings", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    return HttpResponse.json(takings.filter((t) => t.order_id === params.orderId));
  }),

  http.post("*/api/v1/sales-orders/:orderId/take-payment", async ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const o = order(params.orderId);
    if (!o) return fail(404, "NOT_FOUND", "sales order not found");
    if (!at(me, o.site_id, "finance.counter"))
      return fail(403, "FORBIDDEN", "missing permission finance.counter");
    const b = (await request.json()) as Schemas["TakePaymentRequest"];
    const due = dueOf(o);
    if (due === 0) return fail(409, "ORDER_PAID", "the order is paid");
    const codes = (b.mpesa_codes ?? []).map((c) => c.trim().toUpperCase()).filter(Boolean);
    const balance = cents(b.balance);
    const cash = cents(b.cash);
    if (!balance && !cash && !codes.length)
      return fail(422, "VALIDATION_FAILED", "invalid", {
        cash: "add the balance, an M-Pesa code or cash",
      });
    const found: Waiting[] = [];
    for (const [i, c] of codes.entries()) {
      const w = waiting.find((x) => x.code === c);
      if (!w) return fail(409, "MPESA_CODE", `M-Pesa code ${i + 1}: no payment with this code`);
      if (w.branch_id !== o.site_id)
        return fail(
          409,
          "MPESA_OTHER_BRANCH",
          `${c} was paid to ${branchName(w.branch_id)}'s account: confirm it with Check code, then use the balance`,
        );
      found.push(w);
    }
    const mpesa = found.reduce((n, w) => n + cents(w.amount), 0);
    const before = balance + mpesa;
    if (before + cash < due)
      return fail(409, "NOT_ENOUGH", `KES ${text(due - before - cash)} still to pay`);
    if (cash > 0 && before >= due)
      return fail(422, "VALIDATION_FAILED", "invalid", { cash: "the order is paid without it" });
    const lines: Line[] = [];
    let left = due;
    const add = (method: string, amt: number, code: string | null, tendered: number | null) => {
      const held = Math.min(amt, left);
      left -= held;
      lines.push({
        line_no: lines.length + 1,
        method,
        amount: text(amt),
        held: text(held),
        payment_code: code,
        payment_id: crypto.randomUUID(),
        reference: code,
        tendered: tendered === null ? null : text(tendered),
      });
    };
    if (balance) add("balance", balance, null, null);
    for (const w of found) add("mpesa", cents(w.amount), w.code, null);
    let change = 0;
    let kept = 0;
    if (cash) {
      const over = Math.max(0, cash - left);
      if (b.keep_change) kept = over;
      else change = over;
      add("cash", cash - change, null, cash);
    }
    kept += Math.max(0, before - due);
    waiting = waiting.filter((w) => !found.includes(w));
    return HttpResponse.json(newTaking(o, me, due, lines, change, kept), { status: 201 });
  }),

  http.post("*/api/v1/payment-takings/:id/undo", async ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const t = takings.find((x) => x.id === params.id);
    if (!t) return fail(404, "NOT_FOUND", "receipt not found");
    if (!at(me, t.branch_id, "finance.counter"))
      return fail(403, "FORBIDDEN", "missing permission finance.counter");
    const b = (await request.json()) as Schemas["UndoPaymentRequest"];
    if (!b.reason?.trim())
      return fail(422, "VALIDATION_FAILED", "invalid", { reason: "is required" });
    if (t.status !== "taken") return fail(409, "INVALID_STATE", "already undone");
    Object.assign(t, {
      status: "undone",
      undo_reason: b.reason.trim(),
      undone_at: new Date().toISOString(),
      undone_by_name: me.display_name,
      version: t.version + 1,
    });
    return HttpResponse.json(t);
  }),

  http.post("*/api/v1/sales-orders/:orderId/payment-releases", async ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const o = order(params.orderId);
    if (!o) return fail(404, "NOT_FOUND", "sales order not found");
    if (!at(me, o.site_id, "customers.balance.override"))
      return fail(403, "FORBIDDEN", "missing permission customers.balance.override");
    const b = (await request.json()) as Schemas["PaymentReleaseRequest"];
    if (!b.reason?.trim())
      return fail(422, "VALIDATION_FAILED", "invalid", { reason: "is required" });
    if (dueOf(o) === 0) return fail(409, "ORDER_PAID", "the order is paid");
    if (releasedKinds(o.id).includes(b.kind)) return fail(409, "RELEASED", "already released");
    const r: Release = {
      id: crypto.randomUUID(),
      kind: b.kind,
      order_id: o.id,
      order_number: o.number,
      customer_name: o.customer_name,
      branch_id: o.site_id,
      branch_name: branchName(o.site_id),
      reason: b.reason.trim(),
      released_at: new Date().toISOString(),
      released_by_name: me.display_name,
    };
    releases.push(r);
    return HttpResponse.json(r, { status: 201 });
  }),

  http.get("*/api/v1/payments/waiting", ({ request }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const seen = waiting.filter(
      (w) => finance(me) || at(me, w.branch_id, "customers.payment.confirm"),
    );
    return HttpResponse.json(
      seen.sort((a, b) => a.received_at.localeCompare(b.received_at)).map(waitingDto),
    );
  }),

  http.post("*/api/v1/payments/waiting/:receiptId/confirm", async ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const w = waiting.find((x) => x.receipt_id === params.receiptId);
    if (!w) return fail(409, "NOT_WAITING", "the payment is no longer waiting");
    const b = (await request.json()) as Schemas["ConfirmWaitingRequest"];
    const o = order(b.order_id);
    if (!o) return fail(404, "NOT_FOUND", "sales order not found");
    if (!at(me, o.site_id, "customers.payment.confirm"))
      return fail(403, "FORBIDDEN", "missing permission customers.payment.confirm");
    const due = dueOf(o);
    if (due === 0) return fail(409, "ORDER_PAID", "the order is paid");
    const dto = waitingDto(w);
    if (dto.needs_customer_code) {
      const end = b.customer_code_end?.trim().toUpperCase();
      if (!end)
        return fail(
          409,
          "CUSTOMER_CODE_NEEDED",
          "several orders of this amount: type the last 4 characters of the customer's code",
        );
      const code = customerRecord(o.customer_id)?.code ?? "";
      if (!code.toUpperCase().endsWith(end))
        return fail(422, "VALIDATION_FAILED", "invalid", {
          customer_code_end: "doesn't match this order's customer",
        });
    }
    const got = cents(w.amount);
    waiting = waiting.filter((x) => x !== w);
    const t = newTaking(
      o,
      me,
      due,
      [
        {
          line_no: 1,
          method: "mpesa",
          amount: text(got),
          held: text(Math.min(got, due)),
          payment_code: w.code,
          payment_id: crypto.randomUUID(),
          reference: w.code,
          tendered: null,
        },
      ],
      0,
      Math.max(0, got - due),
    );
    const result = got === due ? "paid" : got < due ? "short" : "extra";
    const message =
      result === "paid"
        ? "Paid"
        : result === "short"
          ? `KES ${text(due - got)} still to pay`
          : `Paid; KES ${text(got - due)} stays on the customer's account`;
    return HttpResponse.json({ result, message, taking: t });
  }),

  http.post("*/api/v1/delivery-runs/:runId/driver-link", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const r = warehouseState().runs.find((x) => x.id === params.runId);
    if (!r) return fail(404, "NOT_FOUND", "run not found");
    if (!at(me, r.site_id, "inventory.dispatch.post"))
      return fail(403, "FORBIDDEN", "missing permission inventory.dispatch.post");
    for (const [t, id] of links) if (id === r.id) links.delete(t);
    const token = addDriverLink(r.id);
    return HttpResponse.json({ token, path: `/driver/${token}` }, { status: 201 });
  }),

  http.post("*/api/v1/delivery-runs/:runId/driver-link/cancel", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    for (const [t, id] of links) if (id === params.runId) links.delete(t);
    return new HttpResponse(null, { status: 204 });
  }),

  http.get("*/api/v1/driver-runs/:token", ({ params }) => {
    const id = links.get(params.token as string);
    const r = id ? warehouseState().runs.find((x) => x.id === id) : undefined;
    if (!r || r.status === "completed" || r.status === "cancelled")
      return fail(404, "NOT_FOUND", "the link no longer works");
    return HttpResponse.json({
      run_code: `DR-${String(r.number).padStart(5, "0")}`,
      run_date: r.run_date,
      branch_name: branchName(r.site_id),
      vehicle: r.vehicle ?? null,
      driver: r.driver ?? null,
      status: r.status,
      stops: r.stops.map((s) => {
        const o = order(s.order_id);
        const due = o ? dueOf(o) : 0;
        const credit = o && releasedKinds(o.id).includes("deliver_on_credit");
        const payment = !o || due === 0 ? "paid" : credit ? "on_credit" : "collect";
        return {
          stop_no: s.stop_no,
          customer_name: s.party,
          address: [s.delivery_address, s.delivery_town].filter(Boolean).join(", ") || null,
          order_number: s.order_number ?? null,
          status: s.status,
          payment,
          to_collect: payment === "collect" ? text(due) : null,
        };
      }),
    });
  }),

  http.get("*/api/v1/delivery-runs/:runId/cash", ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const c = runCash(params.runId as string);
    return c ? HttpResponse.json(c) : fail(404, "NOT_FOUND", "run not found");
  }),

  http.get("*/api/v1/finance/day", ({ request }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const day = new URL(request.url).searchParams.get("date") ?? today();
    const runs = warehouseState()
      .runs.filter((r) => r.run_date === day && r.status !== "planned")
      .map((r) => runCash(r.id))
      .filter((c): c is Schemas["RunCashDto"] => !!c);
    return HttpResponse.json({
      day,
      runs,
      releases: releases.filter((r) => r.released_at.slice(0, 10) === day),
      to_invoice: [],
    });
  }),
];
