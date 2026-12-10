//! Mock sales orders API (plan `sales-orders` phases 2–3): drafts with their preview (the
//! quotation view), confirm with earliest-expiry reservations against the products mock's
//! lots, exceptions with four eyes, cancel, extend hold, backorders and allocation. Prices come
//! from the pricing mock (agreement → branch → organization list, BD-55), the customer and its
//! credit from the customers mock. Seeded: a cancelled, two confirmed (one backordered), one
//! awaiting approval (price override) and one draft, all synthetic.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { fromMicro, toMicro } from "../features/products/priceMath";
import { catalogueRecords } from "./catalogue";
import { creditOf, customerRecord, licenceStatus, openOrdersFrom } from "./customers";
import { branches, personas } from "./personas";
import { customerUnitPrice, saleUnitsOf } from "./pricing";
import {
  freeBaseUnits,
  heldLots,
  isGeneralSaleSku,
  releaseLots,
  reserveLots,
  type HeldLot,
} from "./productsModule";
import type { TaskSource } from "./taskSource";

type Order = Schemas["SalesOrderDto"];
type Line = Schemas["OrderLineDto"] & { held: HeldLot[] };
type Exc = Schemas["OrderExceptionDto"];

interface Stored extends Omit<Order, "lines" | "preview" | "hold_expired" | "total"> {
  lines: Line[];
  makers: string[];
  site_id: string;
}

interface State {
  orders: Stored[];
  next: number;
  keys: Map<string, { status: number; body: unknown }>;
}

const HOLD_MS = 4 * 3_600_000;
const user = (id: string) => `00000000-0000-4000-8000-0000000000${id}`;
const AGENT = user("a1");
const HEAD_MAIN = user("ac");
const SITES = [branches.main, branches.mombasa, branches.kisumu];
let db: State | null = null;
let seq = 0;
const nextId = () => `50000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;

export function resetSalesOrders(): void {
  db = null;
  seq = 0;
}

openOrdersFrom((customerId) => {
  const s = state();
  return fromMicro(
    s.orders
      .filter(
        (o) =>
          o.customer_id === customerId &&
          (o.status === "confirmed" || o.status === "awaiting_approval"),
      )
      .reduce((n, o) => n + (toMicro(orderTotal(o)) ?? 0n), 0n),
    2,
  );
});

// ------------------------------------------------------------------- helpers

const now = () => new Date().toISOString();
const todayIso = () => new Date().toISOString().slice(0, 10);
const ago = (ms: number) => new Date(Date.now() - ms).toISOString();
const reference = (n: number) => `SO-${String(n).padStart(5, "0")}`;

function nameOf(id: string): string {
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === id);
  return p?.name ?? "Someone";
}

function persona(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const at = (me: Me, site: string, perm: string) =>
  me.branches.some((b) => b.branch.id === site && b.permissions.includes(perm));
const anywhere = (me: Me, perm: string) =>
  me.organization_permissions.includes(perm) ||
  me.branches.some((b) => b.permissions.includes(perm));
const reads = (me: Me, site: string) =>
  [
    "sales.order.create",
    "sales.order.confirm",
    "sales.order.approve_exception",
    "pricing.override",
  ].some((p) => at(me, site, p)) ||
  me.organization_permissions.includes("customers.credit.approve");

function mayDecide(me: Me, o: Stored, kind: Schemas["ExceptionKindDto"]): boolean {
  if (o.makers.includes(me.user_id)) return false;
  if (kind === "price") return at(me, o.site_id, "pricing.override");
  if (kind === "credit")
    return (
      at(me, o.site_id, "sales.order.approve_exception") ||
      me.organization_permissions.includes("customers.credit.approve")
    );
  return at(me, o.site_id, "sales.order.approve_exception");
}

function fail(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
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
type Result = { status: number; body: unknown };
const reply = (r: Result) => HttpResponse.json(r.body as object, { status: r.status });

/** One Idempotency-Key per intent: a retry replays the first answer. */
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

function skuByCode(code: string) {
  return [...catalogueRecords().values()].find(
    (r): r is Extract<typeof r, { entity: "sku" }> =>
      r.entity === "sku" && (r as { stock_code?: string }).stock_code === code,
  );
}

function skuLabel(id: string): { code: string; label: string } {
  const r = catalogueRecords().get(id) as
    { stock_code?: string; display_label?: string } | undefined;
  return { code: r?.stock_code ?? "SKU", label: r?.display_label ?? "Unknown item" };
}

function perUnit(skuId: string, unit: string): number | null {
  return saleUnitsOf(skuId).find((u) => u.unit_code === unit)?.base_quantity ?? null;
}

const amount = (price: string | null | undefined, units: number) => {
  const p = toMicro(price);
  return p == null ? null : fromMicro(p * BigInt(units), 2);
};

function orderTotal(o: Stored): string {
  return fromMicro(
    o.lines.reduce(
      (n, l) => n + (toMicro(l.unit_price) ?? 0n) * BigInt(l.quantity - l.cancelled_quantity),
      0n,
    ),
    2,
  );
}

const holdOver = (o: Stored) =>
  o.status === "awaiting_approval" && !!o.hold_expires_at && o.hold_expires_at < now();

/** The backend's expiry job, lazily: a hold that ran out gives its stock back. */
function expire(o: Stored) {
  if (!holdOver(o)) return;
  for (const l of o.lines) {
    releaseLots(l.held);
    l.held = [];
  }
}

function site(id: string) {
  return SITES.find((b) => b.id === id) ?? null;
}

// ------------------------------------------------------------------- preview

interface Assessed {
  preview: Schemas["OrderPreviewDto"];
  prices: Map<number, { list: string | null; source: string | null; label: string | null }>;
}

function assess(o: Stored, me: Me | null): Assessed {
  const c = customerRecord(o.customer_id);
  const free = new Map<string, number>();
  const prices: Assessed["prices"] = new Map();
  let total = 0n;
  let noPrice = false;
  const lines = o.lines.map((l): Schemas["LinePreviewDto"] => {
    const list = customerUnitPrice(o.customer_id, l.sku_id, l.unit_code, o.site_id);
    prices.set(l.line_no, {
      list: list?.price ?? null,
      source: list?.source ?? null,
      label: list?.label ?? null,
    });
    if (!list) noPrice = true;
    const price = l.override_price ?? list?.price ?? null;
    const per = l.per_unit || 1;
    if (!free.has(l.sku_id)) free.set(l.sku_id, freeBaseUnits(l.sku_id, o.site_id));
    const left = free.get(l.sku_id)!;
    const units = Math.floor(left / per);
    const take = Math.min(units, l.quantity);
    free.set(l.sku_id, left - take * per);
    const t = amount(price, l.quantity);
    total += toMicro(t) ?? 0n;
    return {
      line_no: l.line_no,
      list_price: list?.price ?? null,
      unit_price: price,
      source: list?.source ?? null,
      minimum_price: null,
      below_minimum: l.override_price ? true : null,
      line_total: t,
      available_units: units,
      would_reserve: take,
      would_short: l.quantity - take,
      not_general_sale: c?.customer_type === "retail_outlet" && !isGeneralSaleSku(l.sku_id),
    };
  });
  const totalText = fromMicro(total, 2);
  const blockers: string[] = [];
  if (noPrice && o.lines.length) blockers.push("NO_PRICE");
  if (lines.some((l) => l.not_general_sale)) blockers.push("NOT_GENERAL_SALE");
  if (c?.status === "on_hold") blockers.push("CUSTOMER_ON_HOLD");
  if (c?.status === "blocked") blockers.push("CUSTOMER_BLOCKED");
  const exceptions: Schemas["ExceptionKindDto"][] = [];
  if (o.lines.some((l) => l.override_price)) exceptions.push("price");
  let credit: Schemas["CreditPreviewDto"] | null = null;
  const figures = c ? creditOf(c, me) : null;
  if (c && figures?.credit_limit != null) {
    const limit = toMicro(figures.credit_limit)!;
    const balance = toMicro(figures.balance) ?? 0n;
    const mine =
      o.status === "confirmed" || o.status === "awaiting_approval"
        ? (toMicro(orderTotal(o)) ?? 0n)
        : 0n;
    const open = (toMicro(figures.open_orders) ?? 0n) - mine;
    const used = balance + open + total;
    credit = {
      limit: figures.credit_limit,
      balance: figures.balance ?? null,
      open_orders: fromMicro(open, 2),
      this_order: totalText,
      used_after: fromMicro(used, 2),
      available_after: fromMicro(limit - used, 2),
      over_limit: used > limit,
    };
    if (used > limit) exceptions.push("credit");
  }
  const licence = licenceStatus(c?.ppb_licence_expires_on ?? null, todayIso());
  if (licence === "expired") exceptions.push("licence");
  return {
    prices,
    preview: {
      today: todayIso(),
      lines,
      total: totalText,
      credit,
      blockers,
      exceptions,
      customer_status: c?.status ?? "active",
      licence_status: licence,
    },
  };
}

// ------------------------------------------------------------------- DTOs

function dto(o: Stored, me: Me | null): Order {
  expire(o);
  const writes =
    !!me && (at(me, o.site_id, "sales.order.create") || at(me, o.site_id, "sales.order.confirm"));
  const expired = holdOver(o);
  const preview =
    writes && (o.status === "draft" || expired) && o.lines.length > 0
      ? assess(o, me).preview
      : null;
  const rest: Partial<Stored> = { ...o };
  delete rest.makers;
  delete rest.site_id;
  return {
    ...(rest as Omit<Stored, "makers" | "site_id">),
    hold_expired: expired,
    total: o.status === "draft" ? (preview?.total ?? "0.00") : orderTotal(o),
    preview,
    lines: o.lines.map(({ held, ...l }) => ({
      ...l,
      line_total: amount(l.unit_price, l.quantity - l.cancelled_quantity),
      batches: held.map((h) => ({
        lot_number: h.lot_number,
        expires_on: h.expires_on,
        base_quantity: h.base_quantity,
      })),
    })),
    exceptions: o.exceptions.map((e) => ({
      ...e,
      can_decide:
        !!me &&
        o.status === "awaiting_approval" &&
        !expired &&
        e.status === "pending" &&
        mayDecide(me, o, e.kind),
    })),
  };
}

function summaryDto(o: Stored): Schemas["SalesOrderSummaryDto"] {
  expire(o);
  return {
    id: o.id,
    reference: o.reference,
    number: o.number,
    status: o.status,
    customer_id: o.customer_id,
    customer_code: o.customer_code,
    customer_name: o.customer_name,
    site_id: o.site_id,
    site_name: o.site.name,
    channel: o.channel,
    source_reference: o.source_reference ?? null,
    created_at: o.created_at,
    created_by_name: o.created_by_name,
    requested_delivery_on: o.requested_delivery_on ?? null,
    hold_expires_at: o.status === "awaiting_approval" ? (o.hold_expires_at ?? null) : null,
    line_count: o.lines.length,
    backordered_lines: o.lines.filter((l) => l.backordered_quantity > 0).length,
    pending_exceptions: o.exceptions.filter((e) => e.status === "pending").length,
    total: o.status === "draft" ? null : orderTotal(o),
  };
}

// ------------------------------------------------------------------- writing

type Draft = Schemas["DraftOrderRequest"];

function readDraft(body: Draft, me: Me): Result | { lines: Line[]; delivery: Order["delivery"] } {
  const fields: Array<{ field: string; message: string }> = [];
  const c = customerRecord(body.customer_id);
  if (!c) return fail(404, "NOT_FOUND", "customer not found");
  if (!site(body.site_id)) return fail(404, "NOT_FOUND", "site not found");
  if (!at(me, body.site_id, "sales.order.create"))
    return fail(403, "FORBIDDEN", "sales.order.create at the site is required");
  let delivery: Order["delivery"] = null;
  if (body.fulfilment === "delivery") {
    const a =
      c.addresses.find((x) => x.label === body.delivery_label) ??
      (body.delivery_label ? null : (c.addresses.find((x) => x.is_default) ?? null));
    if (!a)
      fields.push({ field: "delivery_label", message: "choose one of the customer's addresses" });
    else
      delivery = {
        label: a.label,
        address: a.address,
        town: a.town ?? null,
        route_id: a.route_id ?? null,
      };
  }
  const lines: Line[] = [];
  (body.lines ?? []).forEach((l, i) => {
    const per = perUnit(l.sku_id, l.unit_code);
    if (per == null)
      fields.push({ field: `lines[${i}].unit_code`, message: "not a sale unit of this item" });
    if (!Number.isInteger(l.quantity) || l.quantity < 1 || l.quantity > 1_000_000)
      fields.push({ field: `lines[${i}].quantity`, message: "whole units, 1 to 1,000,000" });
    if (l.override_price && !l.override_reason?.trim())
      fields.push({ field: `lines[${i}].override_reason`, message: "say why this price" });
    const sku = skuLabel(l.sku_id);
    lines.push({
      line_no: i + 1,
      sku_id: l.sku_id,
      stock_code: sku.code,
      sku_label: sku.label,
      unit_code: l.unit_code,
      per_unit: per ?? 1,
      quantity: l.quantity,
      if_short: l.if_short ?? "backorder",
      override_price: l.override_price ?? null,
      override_reason: l.override_price ? (l.override_reason ?? null) : null,
      unit_price: null,
      list_price: null,
      price_source: null,
      below_minimum: null,
      line_total: null,
      reserved_quantity: 0,
      backordered_quantity: 0,
      cancelled_quantity: 0,
      picked_quantity: 0,
      staged_quantity: 0,
      packed_quantity: 0,
      in_transit_quantity: 0,
      delivered_quantity: 0,
      cancel_reason: null,
      backordered_at: null,
      batches: [],
      held: [],
    });
  });
  if (fields.length) return fail(422, "VALIDATION_FAILED", "Check the order", fields);
  return { lines, delivery };
}

function touch(o: Stored, me: Me) {
  o.version += 1;
  o.updated_at = now();
  o.updated_by_name = nameOf(me.user_id);
  if (!o.makers.includes(me.user_id)) o.makers.push(me.user_id);
}

function releaseAll(o: Stored) {
  for (const l of o.lines) {
    releaseLots(l.held);
    l.held = [];
  }
}

function confirm(o: Stored, me: Me, body: Schemas["ConfirmRequest"]): Result {
  const expired = holdOver(o);
  if (o.status !== "draft" && !expired)
    return fail(409, "INVALID_STATE", "only a draft is confirmed");
  if (!o.lines.length) return fail(409, "INVALID_STATE", "the order has no lines");
  const { preview, prices } = assess(o, me);
  if (preview.blockers.length) {
    const code = preview.blockers[0]!;
    return fail(409, code, ORDER_WORDS[code] ?? code);
  }
  const fields: Array<{ field: string; message: string }> = [];
  if (preview.exceptions.includes("credit") && !body.credit_reason?.trim())
    fields.push({
      field: "credit_reason",
      message: `over the limit by KES ${preview.credit ? fromMicro(-(toMicro(preview.credit.available_after) ?? 0n), 2) : ""}: say why`,
    });
  if (preview.exceptions.includes("licence") && !body.licence_reason?.trim())
    fields.push({ field: "licence_reason", message: "the PPB licence has expired: say why" });
  if (fields.length) return fail(422, "VALIDATION_FAILED", "A reason is needed", fields);
  if (expired) {
    releaseAll(o);
    for (const e of o.exceptions) if (e.status === "pending") e.status = "void";
  }
  const t = now();
  for (const l of o.lines) {
    const p = prices.get(l.line_no)!;
    l.list_price = p.list;
    l.unit_price = l.override_price ?? p.list;
    l.price_source = l.override_price ? "override" : p.source;
    l.below_minimum = l.override_price ? true : null;
    l.cancelled_quantity = 0;
    l.cancel_reason = null;
    const units = Math.min(l.quantity, Math.floor(freeBaseUnits(l.sku_id, o.site_id) / l.per_unit));
    l.held = units > 0 ? reserveLots(l.sku_id, o.site_id, units * l.per_unit) : [];
    l.reserved_quantity = units;
    const short = l.quantity - units;
    l.backordered_quantity = l.if_short === "backorder" ? short : 0;
    l.backordered_at = l.if_short === "backorder" && short > 0 ? t : null;
    if (l.if_short === "cancel" && short > 0) {
      l.cancelled_quantity = short;
      l.cancel_reason = "Short at confirmation";
    }
  }
  const exceptions: Exc[] = [];
  const add = (
    kind: Exc["kind"],
    reason: string,
    detail: Record<string, unknown>,
    line_no: number | null = null,
  ) =>
    exceptions.push({
      id: nextId(),
      number: o.exceptions.length + exceptions.length + 1,
      kind,
      line_no,
      reason,
      detail: detail as Record<string, never>,
      status: "pending",
      requested_by: me.user_id,
      requested_by_name: nameOf(me.user_id),
      requested_at: t,
      decided_by: null,
      decided_by_name: null,
      decided_at: null,
      comment: null,
      can_decide: false,
    });
  for (const l of o.lines)
    if (l.override_price)
      add(
        "price",
        l.override_reason ?? "Price typed by hand",
        {
          price: l.override_price,
          list_price: l.list_price,
          below_minimum: true,
          quantity: l.quantity,
          unit_code: l.unit_code,
        },
        l.line_no,
      );
  if (preview.exceptions.includes("credit") && preview.credit)
    add("credit", body.credit_reason!.trim(), {
      limit: preview.credit.limit,
      balance: preview.credit.balance,
      open_orders: preview.credit.open_orders,
      this_order: orderTotal(o),
      used_after: preview.credit.used_after,
      over_by: fromMicro(-(toMicro(preview.credit.available_after) ?? 0n), 2),
    });
  if (preview.exceptions.includes("licence")) {
    const c = customerRecord(o.customer_id);
    add("licence", body.licence_reason!.trim(), {
      expires_on: c?.ppb_licence_expires_on ?? null,
      licence: c?.ppb_licence ?? null,
    });
  }
  o.exceptions.push(...exceptions);
  o.confirmed_at = t;
  o.confirmed_by_name = nameOf(me.user_id);
  if (exceptions.length) {
    o.status = "awaiting_approval";
    o.hold_expires_at = new Date(Date.now() + HOLD_MS).toISOString();
  } else {
    o.status = "confirmed";
    o.hold_expires_at = null;
  }
  touch(o, me);
  return { status: 200, body: dto(o, me) };
}

const ORDER_WORDS: Record<string, string> = {
  NO_PRICE: "a line has no price at the customer's level (BD-55)",
  NOT_GENERAL_SALE: "a retail outlet buys general sale products only (BD-58)",
  CUSTOMER_ON_HOLD: "the customer is on hold",
  CUSTOMER_BLOCKED: "the customer is blocked",
};

// ------------------------------------------------------------------- seed

function state(): State {
  if (db) return db;
  db = { orders: [], next: 41, keys: new Map() };
  const para = skuByCode("SKU-000101");
  const metro = skuByCode("SKU-000102");
  const coast = customerRecord("c2000000-0000-4000-8000-000000000118");
  const uhuru = customerRecord("c2000000-0000-4000-8000-000000000087");
  if (!para || !metro || !coast || !uhuru) return db;
  const held = heldLots(para.id, branches.main.id)[0];
  const take = (base: number): HeldLot[] => (held ? [{ ...held, base_quantity: base }] : []);
  const line = (
    no: number,
    sku: { id: string },
    unit: string,
    qty: number,
    o: Partial<Line> = {},
  ): Line => {
    const s = skuLabel(sku.id);
    return {
      line_no: no,
      sku_id: sku.id,
      stock_code: s.code,
      sku_label: s.label,
      unit_code: unit,
      per_unit: perUnit(sku.id, unit) ?? 1,
      quantity: qty,
      if_short: "backorder",
      override_price: null,
      override_reason: null,
      unit_price: null,
      list_price: null,
      price_source: null,
      below_minimum: null,
      line_total: null,
      reserved_quantity: 0,
      backordered_quantity: 0,
      cancelled_quantity: 0,
      picked_quantity: 0,
      staged_quantity: 0,
      packed_quantity: 0,
      in_transit_quantity: 0,
      delivered_quantity: 0,
      cancel_reason: null,
      backordered_at: null,
      batches: [],
      held: [],
      ...o,
    };
  };
  const order = (
    number: number,
    c: NonNullable<ReturnType<typeof customerRecord>>,
    at_: (typeof branches)[keyof typeof branches],
    by: string,
    channel: Order["channel"],
    created: string,
    o: Partial<Stored>,
  ): Stored => {
    const addr = c.addresses.find((a) => a.is_default);
    return {
      id: `51000000-0000-4000-8000-${String(number).padStart(12, "0")}`,
      reference: reference(number),
      number,
      status: "draft",
      customer_id: c.id,
      customer_code: c.code,
      customer_name: c.name,
      site: { id: at_.id, code: at_.code, name: at_.name },
      site_id: at_.id,
      channel,
      source_reference: null,
      fulfilment: "delivery",
      delivery: addr
        ? {
            label: addr.label,
            address: addr.address,
            town: addr.town ?? null,
            route_id: addr.route_id ?? null,
          }
        : null,
      requested_delivery_on: null,
      note: null,
      price_level: c.price_level,
      hold_expires_at: null,
      created_by: by,
      created_by_name: nameOf(by),
      created_at: created,
      updated_by_name: nameOf(by),
      updated_at: created,
      confirmed_by_name: null,
      confirmed_at: null,
      approved_at: null,
      cancelled_by_name: null,
      cancelled_at: null,
      cancel_reason: null,
      version: 1,
      lines: [],
      exceptions: [],
      makers: [by],
      ...o,
    };
  };
  const day = 86_400_000;
  db.orders.push(
    order(36, uhuru, branches.main, HEAD_MAIN, "phone", ago(6 * day), {
      status: "cancelled",
      version: 2,
      lines: [
        line(1, para, "box", 1, { cancelled_quantity: 1, cancel_reason: "Customer ordered twice" }),
      ],
      cancelled_at: ago(6 * day - 3_600_000),
      cancelled_by_name: nameOf(HEAD_MAIN),
      cancel_reason: "Customer ordered twice",
    }),
    // Holds 100 of the 300 paracetamol units the products mock shows as reserved.
    order(37, uhuru, branches.main, HEAD_MAIN, "phone", ago(3 * day), {
      status: "confirmed",
      version: 2,
      confirmed_at: ago(3 * day - 600_000),
      confirmed_by_name: nameOf(HEAD_MAIN),
      lines: [
        line(1, para, "box", 1, {
          unit_price: "380.00",
          list_price: "380.00",
          price_source: "organization",
          reserved_quantity: 1,
          held: take(100),
        }),
      ],
    }),
    // Metronidazole at Nairobi HQ is all expired: that line waits for stock.
    order(38, coast, branches.main, AGENT, "email", ago(2 * day), {
      status: "confirmed",
      version: 2,
      source_reference: "Order for next week",
      confirmed_at: ago(2 * day - 900_000),
      confirmed_by_name: nameOf(AGENT),
      lines: [
        line(1, metro, "box", 2, {
          unit_price: "360.00",
          list_price: "360.00",
          price_source: "organization",
          backordered_quantity: 2,
          backordered_at: ago(2 * day - 900_000),
        }),
        // Stock has arrived since: "Allocate now" can reserve it (design O6).
        line(2, para, "box", 1, {
          unit_price: "320.00",
          list_price: "320.00",
          price_source: "organization",
          backordered_quantity: 1,
          backordered_at: ago(2 * day - 900_000),
        }),
      ],
    }),
    // Holds the other 200: a hand-typed price waiting for the head of Nairobi HQ.
    order(39, coast, branches.main, AGENT, "phone", ago(3_600_000), {
      status: "awaiting_approval",
      version: 2,
      source_reference: "0712 000 412",
      confirmed_at: ago(3_000_000),
      confirmed_by_name: nameOf(AGENT),
      hold_expires_at: new Date(Date.now() + HOLD_MS - 3_000_000).toISOString(),
      requested_delivery_on: new Date(Date.now() + 2 * day).toISOString().slice(0, 10),
      lines: [
        line(1, para, "box", 2, {
          override_price: "300.00",
          override_reason: "Matching a Nyali competitor's price; buys 2 boxes weekly.",
          unit_price: "300.00",
          list_price: "320.00",
          price_source: "override",
          below_minimum: true,
          reserved_quantity: 2,
          held: take(200),
        }),
      ],
      exceptions: [
        {
          id: "52000000-0000-4000-8000-000000000039",
          number: 1,
          kind: "price",
          line_no: 1,
          reason: "Matching a Nyali competitor's price; buys 2 boxes weekly.",
          detail: {
            price: "300.00",
            list_price: "320.00",
            below_minimum: true,
            quantity: 2,
            unit_code: "box",
          } as unknown as Record<string, never>,
          status: "pending",
          requested_by: AGENT,
          requested_by_name: nameOf(AGENT),
          requested_at: ago(3_000_000),
          decided_by: null,
          decided_by_name: null,
          decided_at: null,
          comment: null,
          can_decide: false,
        },
      ],
    }),
    order(40, coast, branches.mombasa, AGENT, "whatsapp", ago(1_200_000), {
      source_reference: "WA-02418",
      note: "Deliver before 11:00.",
      lines: [line(1, para, "box", 2)],
    }),
  );
  // Through the warehouse (plan `sales-delivery`; the warehouse mock holds their pick lists,
  // packs and runs): delivered on DR-00001, packed for a plain customer, on the road on
  // DR-00002, and picked one short.
  const neema = customerRecord("c2000000-0000-4000-8000-000000000156");
  const priced = {
    unit_price: "380.00",
    list_price: "380.00",
    price_source: "organization",
  } as const;
  const confirmed = (when: number) => ({
    confirmed_at: ago(when),
    confirmed_by_name: nameOf(HEAD_MAIN),
    version: 4,
  });
  db.orders.push(
    order(31, uhuru, branches.main, HEAD_MAIN, "phone", ago(5 * day), {
      status: "delivered",
      ...confirmed(5 * day - 600_000),
      lines: [line(1, para, "box", 1, { ...priced, picked_quantity: 1, delivered_quantity: 1 })],
    }),
    ...(neema
      ? [
          order(32, neema, branches.main, HEAD_MAIN, "phone", ago(day), {
            status: "packed",
            ...confirmed(day - 600_000),
            delivery: { label: "Shop", address: "Moi Avenue", town: "Nairobi", route_id: null },
            lines: [line(1, para, "box", 2, { ...priced, picked_quantity: 2, packed_quantity: 2 })],
          }),
        ]
      : []),
    order(33, coast, branches.main, AGENT, "phone", ago(3 * day), {
      status: "dispatched",
      ...confirmed(3 * day - 600_000),
      lines: [line(1, para, "box", 1, { ...priced, picked_quantity: 1, in_transit_quantity: 1 })],
    }),
    order(34, uhuru, branches.main, HEAD_MAIN, "phone", ago(day), {
      status: "picking",
      ...confirmed(day - 600_000),
      lines: [
        line(1, para, "box", 2, {
          ...priced,
          picked_quantity: 1,
          staged_quantity: 1,
          backordered_quantity: 1,
          backordered_at: ago(20 * 3_600_000),
        }),
      ],
    }),
  );
  return db;
}

// ------------------------------------------------------------------- tasks

export function salesOrderTaskSources(): TaskSource[] {
  const s = state();
  return s.orders.flatMap((o) =>
    o.exceptions
      .filter((e) => e.status !== "void")
      .map((e): TaskSource => ({
        task: {
          type: "sales_order",
          document_id: o.id,
          number: o.number,
          title: `${o.customer_code} ${o.customer_name}`,
          collection: e.kind,
          agreement_id: null,
          agreement_new: false,
          line_no: e.number,
          requested_by: e.requested_by_name,
          requested_at: e.requested_at,
          branch: { id: o.site.id, name: o.site.name },
          stake: [
            { kind: "order_exception", exception_kind: e.kind, reason: e.reason },
            { kind: "party", name: o.customer_name },
            { kind: "total", amount: orderTotal(o) },
          ],
        },
        waiting: e.status === "pending" && o.status === "awaiting_approval" && !holdOver(o),
        makers: o.makers,
        // Credit is also the director's (organization-wide); the mock lists the branch's.
        permission: e.kind === "price" ? "pricing.override" : "sales.order.approve_exception",
        checkedAt: o.site_id,
        decidedBy: e.decided_by ?? null,
        decision:
          e.status === "approved" ? "approved" : e.status === "rejected" ? "rejected" : null,
        decidedAt: e.decided_at ?? null,
      })),
  );
}

// ------------------------------------------------------------------- handlers

const ORDERS = "*/api/v1/sales-orders";

function find(id: unknown): Stored | null {
  return state().orders.find((o) => o.id === id) ?? null;
}

/** An order's reference and customer, for the telesales mock's linked orders. */
/** The stored orders, for the warehouse mock: picking, packing and delivery move their
 *  quantities and status here, so the order screens follow. */
export type StoredOrder = Stored;
export function salesOrderRecords(): Stored[] {
  return state().orders;
}
/** The signed-in persona of a request, and a write's version bump. */
export { persona as orderPersona, touch as touchOrder, nameOf as personaName };

export function orderRef(id: string): { reference: string; customer_id: string } | null {
  const o = find(id);
  return o ? { reference: o.reference, customer_id: o.customer_id } : null;
}

export const salesOrderHandlers = [
  http.get(`${ORDERS}/backorders`, ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "sales.order.confirm"))
      return reply(
        fail(403, "FORBIDDEN", "the backorder list needs sales.order.confirm at a site"),
      );
    const url = new URL(request.url);
    const siteId = url.searchParams.get("site_id");
    const rows = state()
      .orders.filter((o) => o.status === "confirmed" && at(me, o.site_id, "sales.order.confirm"))
      .filter((o) => !siteId || o.site_id === siteId)
      .flatMap((o) =>
        o.lines
          .filter((l) => l.backordered_quantity > 0)
          .map((l): Schemas["BackorderDto"] => ({
            order_id: o.id,
            order_reference: o.reference,
            order_version: o.version,
            customer_id: o.customer_id,
            customer_code: o.customer_code,
            customer_name: o.customer_name,
            site_id: o.site_id,
            line_no: l.line_no,
            sku_id: l.sku_id,
            stock_code: l.stock_code,
            sku_label: l.sku_label,
            unit_code: l.unit_code,
            backordered_quantity: l.backordered_quantity,
            backordered_at: l.backordered_at ?? o.created_at,
            available_units: Math.floor(freeBaseUnits(l.sku_id, o.site_id) / (l.per_unit || 1)),
          })),
      )
      .sort((a, b) => a.backordered_at.localeCompare(b.backordered_at));
    return HttpResponse.json(rows);
  }),

  http.get(ORDERS, ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const url = new URL(request.url);
    const q = (k: string) => url.searchParams.get(k);
    const limit = Number(q("limit") ?? 50);
    const items = state()
      .orders.filter((o) => reads(me, o.site_id))
      .filter((o) => !q("status") || o.status === q("status"))
      .filter((o) => !q("channel") || o.channel === q("channel"))
      .filter((o) => !q("site_id") || o.site_id === q("site_id"))
      .filter((o) => !q("customer_id") || o.customer_id === q("customer_id"))
      .filter((o) => q("mine") !== "true" || o.created_by === me.user_id)
      .filter((o) => !q("from") || o.created_at.slice(0, 10) >= q("from")!)
      .filter((o) => !q("to") || o.created_at.slice(0, 10) <= q("to")!)
      .filter((o) => q("backordered") !== "true" || o.lines.some((l) => l.backordered_quantity > 0))
      .sort((a, b) => b.number - a.number)
      .slice(0, limit)
      .map(summaryDto);
    return HttpResponse.json({ items, next_before: null } satisfies Schemas["SalesOrderPage"]);
  }),

  http.post(ORDERS, async ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Draft;
    return withKey(request, () => {
      const c = customerRecord(body.customer_id);
      if (c?.status === "blocked") return fail(409, "CUSTOMER_BLOCKED", "the customer is blocked");
      const read = readDraft(body, me);
      if ("status" in read) return read;
      const s = state();
      const n = s.next++;
      const sit = site(body.site_id)!;
      const o: Stored = {
        id: nextId(),
        reference: reference(n),
        number: n,
        status: "draft",
        customer_id: c!.id,
        customer_code: c!.code,
        customer_name: c!.name,
        site: { id: sit.id, code: sit.code, name: sit.name },
        site_id: sit.id,
        channel: body.channel,
        source_reference: body.source_reference ?? null,
        fulfilment: body.fulfilment,
        delivery: read.delivery,
        requested_delivery_on: body.requested_delivery_on ?? null,
        note: body.note ?? null,
        price_level: c!.price_level,
        hold_expires_at: null,
        created_by: me.user_id,
        created_by_name: nameOf(me.user_id),
        created_at: now(),
        updated_by_name: nameOf(me.user_id),
        updated_at: now(),
        confirmed_by_name: null,
        confirmed_at: null,
        approved_at: null,
        cancelled_by_name: null,
        cancelled_at: null,
        cancel_reason: null,
        version: 1,
        lines: read.lines,
        exceptions: [],
        makers: [me.user_id],
      };
      s.orders.push(o);
      return { status: 201, body: dto(o, me) };
    });
  }),

  http.get(`${ORDERS}/:id`, ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const o = find(params.id);
    if (!o || !reads(me, o.site_id)) return reply(fail(404, "NOT_FOUND", "sales order not found"));
    return HttpResponse.json(dto(o, me));
  }),

  http.put(`${ORDERS}/:id`, async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Draft;
    return withKey(request, () => {
      const o = find(params.id);
      if (!o) return fail(404, "NOT_FOUND", "sales order not found");
      if (body.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "The order changed since you opened it.");
      if (o.status !== "draft")
        return fail(409, "INVALID_STATE", "a confirmed order is never edited");
      const read = readDraft(body, me);
      if ("status" in read) return read;
      const c = customerRecord(body.customer_id)!;
      const sit = site(body.site_id)!;
      Object.assign(o, {
        customer_id: c.id,
        customer_code: c.code,
        customer_name: c.name,
        price_level: c.price_level,
        site: { id: sit.id, code: sit.code, name: sit.name },
        site_id: sit.id,
        channel: body.channel,
        source_reference: body.source_reference ?? null,
        fulfilment: body.fulfilment,
        delivery: read.delivery,
        requested_delivery_on: body.requested_delivery_on ?? null,
        note: body.note ?? null,
        lines: read.lines,
      });
      touch(o, me);
      return { status: 200, body: dto(o, me) };
    });
  }),

  http.post(`${ORDERS}/:id/confirm`, async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Schemas["ConfirmRequest"];
    return withKey(request, () => {
      const o = find(params.id);
      if (!o) return fail(404, "NOT_FOUND", "sales order not found");
      if (!at(me, o.site_id, "sales.order.confirm"))
        return fail(403, "FORBIDDEN", "sales.order.confirm at the site is required");
      if (body.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "The order changed since you opened it.");
      return confirm(o, me, body);
    });
  }),

  http.post(`${ORDERS}/:id/exceptions/:eid/decision`, async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Schemas["DecisionRequest"];
    return withKey(request, () => {
      const o = find(params.id);
      const e = o?.exceptions.find((x) => x.id === params.eid);
      if (!o || !e) return fail(404, "NOT_FOUND", "exception not found");
      if (o.makers.includes(me.user_id))
        return fail(403, "SELF_APPROVAL", "You created this. Another approver must decide.");
      if (!mayDecide(me, o, e.kind)) return fail(403, "FORBIDDEN", "Your roles don't allow this.");
      if (body.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "The order changed since you opened it.");
      if (holdOver(o)) return fail(409, "HOLD_EXPIRED", "the 4-hour hold ran out; confirm again");
      if (o.status !== "awaiting_approval" || e.status !== "pending")
        return fail(409, "INVALID_STATE", "this exception is not waiting");
      const comment = body.comment?.trim() ?? "";
      if (!comment && (body.decision === "reject" || e.kind !== "price"))
        return fail(422, "VALIDATION_FAILED", "A comment is needed", [
          { field: "comment", message: "say why" },
        ]);
      const t = now();
      e.status = body.decision === "approve" ? "approved" : "rejected";
      e.decided_by = me.user_id;
      e.decided_by_name = nameOf(me.user_id);
      e.decided_at = t;
      e.comment = comment || null;
      if (body.decision === "reject") {
        for (const x of o.exceptions) if (x.status === "pending") x.status = "void";
        releaseAll(o);
        for (const l of o.lines) {
          l.reserved_quantity = 0;
          l.backordered_quantity = 0;
          l.backordered_at = null;
          l.cancelled_quantity = 0;
          l.cancel_reason = null;
          l.unit_price = null;
          l.price_source = null;
        }
        o.status = "draft";
        o.hold_expires_at = null;
        o.confirmed_at = null;
        o.confirmed_by_name = null;
      } else if (!o.exceptions.some((x) => x.status === "pending")) {
        o.status = "confirmed";
        o.approved_at = t;
        o.hold_expires_at = null;
      }
      o.version += 1;
      o.updated_at = t;
      o.updated_by_name = nameOf(me.user_id);
      return { status: 200, body: dto(o, me) };
    });
  }),

  http.post(`${ORDERS}/:id/cancel`, async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Schemas["CancelRequest"];
    return withKey(request, () => {
      const o = find(params.id);
      if (!o) return fail(404, "NOT_FOUND", "sales order not found");
      const perm = o.status === "draft" ? "sales.order.create" : "sales.order.confirm";
      if (!at(me, o.site_id, perm))
        return fail(403, "FORBIDDEN", `${perm} at the site is required`);
      if (body.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "The order changed since you opened it.");
      if (o.status === "cancelled") return fail(409, "INVALID_STATE", "already cancelled");
      const reason = body.reason?.trim();
      if (!reason)
        return fail(422, "VALIDATION_FAILED", "A reason is needed", [
          { field: "reason", message: "say why" },
        ]);
      const t = now();
      const cancelLine = (l: Line) => {
        const open =
          o.status === "draft"
            ? l.quantity - l.cancelled_quantity
            : l.reserved_quantity + l.backordered_quantity;
        releaseLots(l.held);
        l.held = [];
        l.cancelled_quantity += open;
        l.reserved_quantity = 0;
        l.backordered_quantity = 0;
        l.cancel_reason = reason;
      };
      if (body.line_no != null) {
        const l = o.lines.find((x) => x.line_no === body.line_no);
        if (!l)
          return fail(422, "VALIDATION_FAILED", "no such line", [
            { field: "line_no", message: "no such line" },
          ]);
        if (l.reserved_quantity + l.backordered_quantity === 0)
          return fail(409, "INVALID_STATE", "nothing left on this line");
        cancelLine(l);
        if (
          o.lines.every((x) => x.reserved_quantity + x.backordered_quantity === 0) &&
          o.status !== "draft"
        ) {
          o.status = "cancelled";
          o.cancelled_at = t;
          o.cancelled_by_name = nameOf(me.user_id);
          o.cancel_reason = reason;
          for (const x of o.exceptions) if (x.status === "pending") x.status = "void";
        }
      } else {
        o.lines.forEach(cancelLine);
        for (const x of o.exceptions) if (x.status === "pending") x.status = "void";
        o.status = "cancelled";
        o.hold_expires_at = null;
        o.cancelled_at = t;
        o.cancelled_by_name = nameOf(me.user_id);
        o.cancel_reason = reason;
      }
      o.version += 1;
      o.updated_at = t;
      o.updated_by_name = nameOf(me.user_id);
      return { status: 200, body: dto(o, me) };
    });
  }),

  http.post(`${ORDERS}/:id/extend-hold`, async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Schemas["VersionRequest"];
    return withKey(request, () => {
      const o = find(params.id);
      if (!o) return fail(404, "NOT_FOUND", "sales order not found");
      if (!at(me, o.site_id, "sales.order.confirm"))
        return fail(403, "FORBIDDEN", "sales.order.confirm at the site is required");
      if (body.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "The order changed since you opened it.");
      if (holdOver(o)) return fail(409, "HOLD_EXPIRED", "the hold ran out; confirm again");
      if (o.status !== "awaiting_approval") return fail(409, "INVALID_STATE", "nothing is on hold");
      o.hold_expires_at = new Date(Date.now() + HOLD_MS).toISOString();
      o.version += 1;
      o.updated_at = now();
      return { status: 200, body: dto(o, me) };
    });
  }),

  http.post(`${ORDERS}/:id/lines/:line/allocate`, async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as Schemas["AllocateRequest"];
    return withKey(request, () => {
      const o = find(params.id);
      const l = o?.lines.find((x) => x.line_no === Number(params.line));
      if (!o || !l) return fail(404, "NOT_FOUND", "order line not found");
      if (!at(me, o.site_id, "sales.order.confirm"))
        return fail(403, "FORBIDDEN", "sales.order.confirm at the site is required");
      if (body.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "The order changed since you opened it.");
      if (o.status !== "confirmed" || l.backordered_quantity === 0)
        return fail(409, "INVALID_STATE", "nothing backordered on this line");
      const want = Math.min(body.quantity ?? l.backordered_quantity, l.backordered_quantity);
      const units = Math.min(want, Math.floor(freeBaseUnits(l.sku_id, o.site_id) / l.per_unit));
      if (units === 0) return fail(409, "INSUFFICIENT_STOCK", "no stock is free for this line yet");
      l.held.push(...reserveLots(l.sku_id, o.site_id, units * l.per_unit));
      l.reserved_quantity += units;
      l.backordered_quantity -= units;
      o.version += 1;
      o.updated_at = now();
      return { status: 200, body: dto(o, me) };
    });
  }),
];
