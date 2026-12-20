//! Sales order words and rules the screens share (plan `sales-orders` phase 3, designs O1–O6,
//! X2): status and channel labels, who may do what where, the draft form and its checks, the
//! review's "what will happen", the order's activity, and the WhatsApp text. Pure, so it is
//! unit-tested. The API enforces every rule; these only decide what to show and say.

import type { Me, Schemas } from "../../api/client";
import { formatKes, fromMicro, toMicro } from "../products/priceMath";
import { canAt } from "../products/stockAdjust";
import type {
  DraftOrderRequest,
  ExceptionKind,
  Fulfilment,
  OrderChannel,
  OrderException,
  OrderStatus,
  SalesOrder,
  ShortAction,
} from "./api";

// ------------------------------------------------------------------- labels

export const ORDER_STATUSES: OrderStatus[] = [
  "draft",
  "awaiting_approval",
  "confirmed",
  "picking",
  "packed",
  "dispatched",
  "partly_delivered",
  "delivered",
  "cancelled",
];
export const STATUS_LABEL: Record<OrderStatus, string> = {
  draft: "Draft",
  awaiting_approval: "Awaiting approval",
  confirmed: "Confirmed",
  picking: "Picking",
  packed: "Packed",
  dispatched: "Dispatched",
  partly_delivered: "Partly delivered",
  delivered: "Delivered",
  cancelled: "Cancelled",
};
export const STATUS_TONE: Record<OrderStatus, string> = {
  draft: "bg-line/60 text-ink-muted",
  awaiting_approval: "bg-warning-50 text-warning",
  confirmed: "bg-success-50 text-success",
  picking: "bg-info-50 text-brand-700",
  packed: "bg-info-50 text-brand-700",
  dispatched: "bg-info-50 text-brand-700",
  partly_delivered: "bg-warning-50 text-warning",
  delivered: "bg-success-50 text-success",
  cancelled: "bg-danger-50 text-danger",
};

/** The ways a new order arrives. Medina is not a shop: nobody walks in (walkthrough
 *  2026-12-19), so `walk_in` is only a label of older orders. */
export const CHANNELS: OrderChannel[] = ["phone", "whatsapp", "email", "other"];
/** Every channel an order may carry, for reading and filtering old ones. */
export const ALL_CHANNELS: OrderChannel[] = [...CHANNELS, "walk_in"];
export const CHANNEL_LABEL: Record<OrderChannel, string> = {
  phone: "Phone",
  whatsapp: "WhatsApp",
  email: "Email",
  walk_in: "Walk-in",
  other: "Other",
};
/** What the channel's reference is called on the form (design O2). */
export const SOURCE_LABEL: Record<OrderChannel, string> = {
  phone: "Caller's phone",
  whatsapp: "WhatsApp number or message reference",
  email: "Email subject",
  walk_in: "Customer name and phone (optional)",
  other: "Reference",
};

export const EXCEPTION_LABEL: Record<ExceptionKind, string> = {
  price: "Price override",
  credit: "Over credit limit",
  licence: "Licence expired",
  payment: "Payment before delivery",
};
/** Who decides each exception (BD-06, BD-56). */
export const EXCEPTION_APPROVER: Record<ExceptionKind, string> = {
  price: "a sales supervisor or head of branch",
  credit: "the head of the selling branch or the director",
  licence: "the head of the selling branch",
  payment: "finance, once it is paid in full",
};

export const PRICE_SOURCE_LABEL: Record<string, string> = {
  agreement: "Agreement",
  branch: "Branch list",
  organization: "Organization list",
  override: "Override",
};

export const ORDER_ERROR: Record<string, string> = {
  NO_PRICE: "A line has no price for this customer. Remove it or ask finance to price it.",
  NOT_GENERAL_SALE:
    "This customer is a retail outlet: it buys general sale products only. Remove the marked lines.",
  CUSTOMER_ON_HOLD: "The customer is on hold: the order can be saved but not confirmed.",
  CUSTOMER_BLOCKED: "The customer is blocked: no new orders.",
  HOLD_EXPIRED: "The 4-hour hold ran out. Confirm the order again to hold stock and ask anew.",
  INVALID_STATE: "This order has moved on. Reload to see where it is.",
  VERSION_CONFLICT: "Someone changed this order. Reload to see their changes.",
  SELF_APPROVAL: "You created this. Another approver must decide.",
};

export function isOrderStatus(v: unknown): v is OrderStatus {
  return typeof v === "string" && (ORDER_STATUSES as string[]).includes(v);
}
export function isOrderChannel(v: unknown): v is OrderChannel {
  return typeof v === "string" && (ALL_CHANNELS as string[]).includes(v);
}

/** "SO-00042". */
export function orderNumber(n: number): string {
  return `SO-${String(n).padStart(5, "0")}`;
}

// ------------------------------------------------------------------- times

/** "17:30", or "Wed 17:30" when not today. */
export function holdTime(iso: string | null | undefined, now: Date = new Date()): string {
  if (!iso) return "—";
  const d = new Date(iso);
  const time = d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  return d.toDateString() === now.toDateString()
    ? time
    : `${d.toLocaleDateString("en-GB", { weekday: "short" })} ${time}`;
}

/** "07 Dec 13:31". */
export function stamp(iso: string): string {
  const d = new Date(iso);
  return `${d.toLocaleDateString("en-GB", { day: "2-digit", month: "short" })} ${d.toLocaleTimeString(
    "en-GB",
    { hour: "2-digit", minute: "2-digit" },
  )}`;
}

// ------------------------------------------------------------------- access

export interface SalesAccess {
  /** May open the orders screens at all. */
  read: boolean;
  /** Sites where the user writes orders (BD-27: telesales hold main-warehouse grants). */
  createSites: Array<{ id: string; name: string }>;
  create: (site: string | null | undefined) => boolean;
  confirm: (site: string | null | undefined) => boolean;
  /** Holds `sales.order.confirm` somewhere: the backorders list. */
  backorders: boolean;
}

const SALES_READ = [
  "sales.order.create",
  "sales.order.confirm",
  "sales.order.approve_exception",
  "pricing.override",
];

export function salesAccess(me: Me): SalesAccess {
  const branchHas = (p: string) => me.branches.some((b) => b.permissions.includes(p));
  const createSites = me.branches
    .filter((b) => b.branch.active && b.permissions.includes("sales.order.create"))
    .map((b) => b.branch)
    // The working branch first.
    .sort((a, b) => Number(b.id === me.working_branch_id) - Number(a.id === me.working_branch_id))
    .map((b) => ({ id: b.id, name: b.name }));
  return {
    read:
      SALES_READ.some(branchHas) ||
      me.organization_permissions.includes("customers.credit.approve") ||
      // Finance confirms pay-first orders are paid.
      me.organization_permissions.includes("finance.manage"),
    createSites,
    create: (site) => canAt(me, site, "sales.order.create"),
    confirm: (site) => canAt(me, site, "sales.order.confirm"),
    backorders: branchHas("sales.order.confirm"),
  };
}

// ------------------------------------------------------------------- list search

export interface OrdersSearch {
  status?: OrderStatus;
  channel?: OrderChannel;
  branch?: string;
  customer?: string;
  mine?: boolean;
  from?: string;
  to?: string;
  backordered?: boolean;
  /** Text matched on the loaded page: number, customer, reference, creator. */
  q?: string;
}

const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : undefined);
const flag = (v: unknown) => (v === true || v === "true" ? true : undefined);

export function ordersSearch(s: Record<string, unknown>): OrdersSearch {
  const date = (v: unknown) => {
    const t = str(v);
    return t && DATE_RE.test(t) ? t : undefined;
  };
  return {
    status: isOrderStatus(s.status) ? s.status : undefined,
    channel: isOrderChannel(s.channel) ? s.channel : undefined,
    branch: str(s.branch),
    customer: str(s.customer),
    mine: flag(s.mine),
    from: date(s.from),
    to: date(s.to),
    backordered: flag(s.backordered),
    q: str(s.q),
  };
}

// ------------------------------------------------------------------- the draft form

export interface LineForm {
  /** A local key for React; not sent. */
  key: string;
  sku_id: string;
  sku_label: string;
  /** "tablet": the pack reads "100 tablets per box" (not sent; unknown on a saved line). */
  base_unit?: string;
  unit_code: string;
  quantity: string;
  /** A price typed by hand (needs approval; product owner 2026-12-08). */
  override: boolean;
  override_price: string;
  override_reason: string;
  if_short: ShortAction;
}

export interface OrderCustomer {
  id: string;
  code: string;
  name: string;
  status: Schemas["CustomerStatusDto"];
}

export interface OrderForm {
  channel: OrderChannel;
  source_reference: string;
  /** The email subject the order came with. */
  source_subject: string;
  /** The customer's own purchase order number. */
  customer_po: string;
  /** Who received the order (a colleague), if not the person entering it. */
  received_by: string;
  /** Who the sale is credited to; empty = the person entering it (the API's default). */
  salesperson_id: string;
  customer: OrderCustomer | null;
  site_id: string;
  fulfilment: Fulfilment;
  /** Where to deliver, as typed: the customer's saved address until changed. A new place is
   *  saved to the customer when the order is confirmed. Unused when the customer collects. */
  delivery_address: string;
  requested_delivery_on: string;
  note: string;
  lines: LineForm[];
}

let lineSeq = 0;
export function newLine(sku: { id: string; label: string; baseUnit?: string }): LineForm {
  lineSeq += 1;
  return {
    key: `l${lineSeq}`,
    sku_id: sku.id,
    sku_label: sku.label,
    ...(sku.baseUnit ? { base_unit: sku.baseUnit } : {}),
    unit_code: "",
    quantity: "1",
    override: false,
    override_price: "",
    override_reason: "",
    if_short: "backorder",
  };
}

export function emptyForm(siteId: string, channel: OrderChannel = "phone"): OrderForm {
  return {
    channel,
    source_reference: "",
    source_subject: "",
    customer_po: "",
    received_by: "",
    salesperson_id: "",
    customer: null,
    site_id: siteId,
    fulfilment: "delivery",
    delivery_address: "",
    requested_delivery_on: "",
    note: "",
    lines: [],
  };
}

/** An address as one line of text: "Moi Avenue, opposite the market, Mombasa". */
export function placeText(a: { address: string; town?: string | null }): string {
  return [a.address, a.town].filter(Boolean).join(", ");
}

/** The saved address a new order starts with: the default one, else the first. */
export function savedPlace(
  addresses: Array<{ address: string; town?: string | null; is_default: boolean }>,
): string {
  const a = addresses.find((x) => x.is_default) ?? addresses[0];
  return a ? placeText(a) : "";
}

/** A saved draft back into the form. */
export function formFromOrder(o: SalesOrder): OrderForm {
  return {
    channel: o.channel,
    source_reference: o.source_reference ?? "",
    source_subject: o.source_subject ?? "",
    customer_po: o.customer_po ?? "",
    received_by: o.received_by ?? "",
    salesperson_id: o.salesperson_id ?? "",
    customer: { id: o.customer_id, code: o.customer_code, name: o.customer_name, status: "active" },
    site_id: o.site.id,
    fulfilment: o.fulfilment,
    delivery_address: o.delivery ? placeText(o.delivery) : "",
    requested_delivery_on: o.requested_delivery_on ?? "",
    note: o.note ?? "",
    lines: o.lines.map((l) => {
      lineSeq += 1;
      return {
        key: `l${lineSeq}`,
        sku_id: l.sku_id,
        sku_label: l.sku_label,
        unit_code: l.unit_code,
        quantity: String(l.quantity),
        override: l.override_price != null,
        override_price: l.override_price ?? "",
        override_reason: l.override_reason ?? "",
        if_short: l.if_short,
      };
    }),
  };
}

export interface OrderErrors {
  customer?: string;
  /** Provenance fields the API refused (salesperson, received by, PO, subject). */
  provenance?: string;
  site?: string;
  delivery?: string;
  requested?: string;
  lines?: string;
  line?: Record<string, { unit?: string; quantity?: string; price?: string; reason?: string }>;
}

const MONEY_RE = /^\d{1,12}(\.\d{1,2})?$/;

/** Whole units 1–1,000,000, or null. */
export function parseQuantity(raw: string): number | null {
  const t = raw.trim();
  if (!/^\d{1,7}$/.test(t)) return null;
  const n = Number(t);
  return n >= 1 && n <= 1_000_000 ? n : null;
}

export function checkOrder(f: OrderForm, today: string): OrderErrors {
  const e: OrderErrors = {};
  if (!f.customer) e.customer = "Choose the customer.";
  if (!f.site_id) e.site = "Choose the selling branch.";
  if (f.requested_delivery_on && f.requested_delivery_on < today)
    e.requested = "The delivery date can't be in the past.";
  if (f.fulfilment === "delivery" && f.customer && !f.delivery_address.trim())
    e.delivery = "Say where to deliver, or tick Customer will collect.";
  if (f.delivery_address.trim().length > 300)
    e.delivery = "Delivery location: 300 characters at most.";
  if (f.lines.length > 200) e.lines = "An order holds up to 200 lines.";
  if (f.customer_po.trim().length > 100) e.provenance = "Customer PO: 100 characters at most.";
  if (f.source_subject.trim().length > 200) e.provenance = "Subject: 200 characters at most.";
  const line: NonNullable<OrderErrors["line"]> = {};
  const seen = new Set<string>();
  for (const l of f.lines) {
    const le: NonNullable<OrderErrors["line"]>[string] = {};
    if (!l.unit_code) le.unit = "Choose the unit.";
    if (parseQuantity(l.quantity) == null) le.quantity = "Whole units, 1 or more.";
    if (l.override) {
      const p = l.override_price.trim();
      if (!MONEY_RE.test(p) || toMicro(p) === 0n) le.price = "A price in KES, like 280.00.";
      if (!l.override_reason.trim()) le.reason = "Say why this price (the approver reads it).";
    }
    const k = `${l.sku_id}:${l.unit_code}`;
    if (l.unit_code && seen.has(k)) le.unit = "This unit is already on the order.";
    seen.add(k);
    if (Object.keys(le).length > 0) line[l.key] = le;
  }
  if (Object.keys(line).length > 0) e.line = line;
  return e;
}

export function hasErrors(e: OrderErrors): boolean {
  return Object.keys(e).length > 0;
}

export function orderBody(f: OrderForm, expectedVersion?: number): DraftOrderRequest {
  return {
    channel: f.channel,
    customer_id: f.customer?.id ?? "",
    site_id: f.site_id,
    fulfilment: f.fulfilment,
    delivery_label: null,
    delivery_address: f.fulfilment === "delivery" ? f.delivery_address.trim() || null : null,
    requested_delivery_on: f.requested_delivery_on || null,
    source_reference: f.source_reference.trim() || null,
    source_subject: f.source_subject.trim() || null,
    customer_po: f.customer_po.trim() || null,
    received_by: f.received_by || null,
    ...(f.salesperson_id ? { salesperson_id: f.salesperson_id } : {}),
    note: f.note.trim() || null,
    lines: f.lines.map((l) => ({
      sku_id: l.sku_id,
      unit_code: l.unit_code,
      quantity: parseQuantity(l.quantity) ?? 0,
      if_short: l.if_short,
      override_price: l.override ? l.override_price.trim() : null,
      override_reason: l.override ? l.override_reason.trim() : null,
    })),
    ...(expectedVersion != null ? { expected_version: expectedVersion } : {}),
  };
}

/** The API's VALIDATION_FAILED fields onto the form (`lines[2].quantity` → that line). */
export function apiOrderErrors(
  fields: Array<{ field: string; message: string }>,
  lines: LineForm[],
): OrderErrors {
  const e: OrderErrors = {};
  for (const { field, message } of fields) {
    const m = /^lines\[(\d+)\]\.?(\w+)?/.exec(field);
    if (m) {
      const l = lines[Number(m[1])];
      if (!l) {
        e.lines = message;
        continue;
      }
      e.line ??= {};
      const slot = e.line[l.key] ?? {};
      const part = m[2] ?? "";
      if (part.startsWith("override_reason")) slot.reason = message;
      else if (part.startsWith("override_price") || part === "price") slot.price = message;
      else if (part === "unit_code" || part === "sku_id") slot.unit = message;
      else slot.quantity = message;
      e.line[l.key] = slot;
    } else if (field === "customer_id") e.customer = message;
    else if (field === "site_id") e.site = message;
    else if (field.startsWith("delivery")) e.delivery = message;
    else if (field === "requested_delivery_on") e.requested = message;
    else if (["salesperson_id", "received_by", "customer_po", "source_subject"].includes(field))
      e.provenance = `${PROVENANCE_FIELD[field] ?? field}: ${message}`;
    else e.lines = message;
  }
  return e;
}

const PROVENANCE_FIELD: Record<string, string> = {
  salesperson_id: "Salesperson",
  received_by: "Received by",
  customer_po: "Customer PO",
  source_subject: "Subject",
};

// ------------------------------------------------------------------- money

/** Price × units, exact, two places. */
export function lineAmount(price: string | null | undefined, units: number): string | null {
  const p = toMicro(price);
  return p == null ? null : fromMicro(p * BigInt(units), 2);
}

/** The sum of decimal strings, two places. */
export function sum(values: Array<string | null | undefined>): string {
  return fromMicro(
    values.reduce<bigint>((n, v) => n + (toMicro(v) ?? 0n), 0n),
    2,
  );
}

/** "−9.09%": the change from `from` to `to`, two places; null when either is missing. */
export function percentChange(from: string | null | undefined, to: string | null | undefined) {
  const a = toMicro(from);
  const b = toMicro(to);
  if (a == null || b == null || a === 0n) return null;
  const bp = ((b - a) * 1_000_000n) / a; // ten-thousandths of a percent
  const rounded = Number(bp) / 10_000;
  const s = Math.abs(rounded).toFixed(2);
  return `${rounded < 0 ? "−" : "+"}${s}%`;
}

// ------------------------------------------------------------------- review (O3)

export interface Outcome {
  /** One sentence per effect, in the design's order. */
  stock: string;
  approvals: string | null;
  hold: string;
}

/** Design O3 "When you press Confirm": what the preview says confirming will do now. */
export function confirmOutcome(o: SalesOrder): Outcome | null {
  const p = o.preview;
  if (!p) return null;
  const full = p.lines.filter((l) => l.would_short === 0 && l.would_reserve > 0).length;
  const partial = p.lines.filter((l) => l.would_short > 0 && l.would_reserve > 0);
  const none = p.lines.filter((l) => l.would_reserve === 0);
  const unit = (lineNo: number) => o.lines.find((l) => l.line_no === lineNo)?.unit_code ?? "";
  const parts: string[] = [];
  if (full) parts.push(`${full} ${full === 1 ? "line" : "lines"} fully reserved`);
  for (const l of partial)
    parts.push(
      `line ${l.line_no} partly reserved (${l.would_reserve} of ${l.would_reserve + l.would_short} ${unit(l.line_no)})`,
    );
  if (none.length)
    parts.push(`${none.length} ${none.length === 1 ? "line has" : "lines have"} no stock free`);
  const shorts = p.lines
    .filter((l) => l.would_short > 0)
    .map((l) => {
      const line = o.lines.find((x) => x.line_no === l.line_no);
      const verb = line?.if_short === "cancel" ? "cancelled" : "backordered";
      return `${l.would_short} ${unit(l.line_no)} ${verb}`;
    });
  const stock =
    (parts.length ? `${capital(parts.join(", "))}` : "Nothing to reserve") +
    (shorts.length ? `; ${shorts.join(", ")}.` : ".");
  const kinds = p.exceptions;
  const approvals = kinds.length
    ? `Needs approval: ${kinds.map((k) => EXCEPTION_LABEL[k].toLowerCase()).join(" and ")} (${[
        ...new Set(kinds.map((k) => EXCEPTION_APPROVER[k])),
      ].join("; ")}).`
    : null;
  const hold = onlyPayment(kinds)
    ? "This customer pays first: stock is held for 4 hours while finance confirms the payment in full; prices are frozen on each line."
    : kinds.length
      ? "Stock is held for 4 hours while it waits for approval; prices are frozen on each line."
      : "Stock is held until the order is picked or cancelled; prices are frozen on each line.";
  return { stock, approvals, hold };
}

const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/** Payment is all that is waited for: the order is "Awaiting payment". */
export function onlyPayment(kinds: ExceptionKind[]): boolean {
  return kinds.length > 0 && kinds.every((k) => k === "payment");
}

/** An order held only until finance confirms a pay-first customer has paid. */
export function awaitingPayment(o: Pick<SalesOrder, "status" | "exceptions">): boolean {
  return (
    o.status === "awaiting_approval" &&
    onlyPayment((o.exceptions ?? []).filter((e) => e.status === "pending").map((e) => e.kind))
  );
}

/** The reasons confirming needs now (credit over limit, licence expired). */
export function reasonsNeeded(o: SalesOrder): { credit: boolean; licence: boolean } {
  const kinds = o.preview?.exceptions ?? [];
  return { credit: kinds.includes("credit"), licence: kinds.includes("licence") };
}

// ------------------------------------------------------------------- detail (O4)

export interface Activity {
  at: string;
  text: string;
  detail?: string | null;
}

/** Design O4 "Activity", newest first, from what the order records. */
export function activity(o: SalesOrder): Activity[] {
  const out: Activity[] = [];
  const via = o.source_reference ? ` · ${o.source_reference}` : "";
  out.push({
    at: o.created_at,
    text: `Draft created from ${CHANNEL_LABEL[o.channel]}${via} · ${o.created_by_name}`,
  });
  for (const e of o.exceptions) {
    out.push({
      at: e.requested_at,
      text: `${EXCEPTION_LABEL[e.kind]} requested by ${e.requested_by_name}`,
      detail: e.reason,
    });
    if (e.decided_at && (e.status === "approved" || e.status === "rejected"))
      out.push({
        at: e.decided_at,
        text: `${EXCEPTION_LABEL[e.kind]} ${e.status} by ${e.decided_by_name ?? "someone"}`,
        detail: e.comment,
      });
  }
  if (o.confirmed_at)
    out.push({
      at: o.confirmed_at,
      text: `Confirmed by ${o.confirmed_by_name ?? "someone"}${
        o.exceptions.some((e) => e.status === "pending" || e.status === "approved")
          ? " · sent for approval"
          : ""
      }`,
    });
  for (const l of o.lines)
    if (l.backordered_at && l.backordered_quantity > 0)
      out.push({
        at: l.backordered_at,
        text: `${l.backordered_quantity} ${l.unit_code} ${l.sku_label} backordered`,
      });
  if (o.approved_at) out.push({ at: o.approved_at, text: "Approved: order confirmed" });
  if (o.cancelled_at)
    out.push({
      at: o.cancelled_at,
      text: `Cancelled by ${o.cancelled_by_name ?? "someone"}`,
      detail: o.cancel_reason,
    });
  return out.sort((a, b) => b.at.localeCompare(a.at));
}

/** The steps of design O4's tracker this slice records, with where the order is. */
export function steps(
  o: SalesOrder,
): Array<{ label: string; at: string | null; done: boolean; current: boolean }> {
  const waited = o.exceptions.length > 0;
  const rank: Record<OrderStatus, number> = {
    draft: 0,
    awaiting_approval: 1,
    confirmed: 2,
    picking: 3,
    packed: 4,
    dispatched: 5,
    partly_delivered: 6,
    delivered: 6,
    cancelled: -1,
  };
  const r = rank[o.status];
  const sum = (f: (l: SalesOrder["lines"][number]) => number) =>
    o.lines.reduce((n, l) => n + f(l), 0);
  // Later steps have no timestamp on the order: done when the status or a line got there.
  const picked = r >= 3 || sum((l) => l.picked_quantity) > 0;
  const packed = r >= 4 || sum((l) => l.packed_quantity + l.in_transit_quantity) > 0;
  const dispatched = r >= 5 || sum((l) => l.in_transit_quantity + l.delivered_quantity) > 0;
  const delivered = r === 6;
  const list = [
    { label: "Draft", at: o.created_at, done: true },
    ...(waited || o.status === "awaiting_approval"
      ? [
          {
            label: "Awaiting approval",
            at: o.status === "draft" ? null : (o.confirmed_at ?? null),
            done: o.status !== "draft",
          },
        ]
      : []),
    {
      label: "Confirmed",
      at: r >= 2 ? (o.approved_at ?? o.confirmed_at ?? null) : null,
      done: r >= 2,
    },
    { label: "Picked", at: null, done: picked },
    { label: "Packed", at: null, done: packed },
    { label: "Dispatched", at: null, done: dispatched },
    {
      label: o.status === "partly_delivered" ? "Partly delivered" : "Delivered",
      at: null,
      done: delivered,
    },
  ];
  const currentLabel: Partial<Record<OrderStatus, string>> = {
    draft: "Draft",
    awaiting_approval: "Awaiting approval",
    confirmed: "Confirmed",
    picking: "Picked",
    packed: "Packed",
    dispatched: "Dispatched",
    partly_delivered: "Partly delivered",
    delivered: "Delivered",
  };
  return list.map((s) => ({ ...s, current: s.label === currentLabel[o.status] }));
}

/** Units still open on a line: held, waiting for stock, or picked and not yet on the road. */
export const openUnits = (l: {
  reserved_quantity: number;
  backordered_quantity: number;
  staged_quantity: number;
  packed_quantity: number;
}) => l.reserved_quantity + l.backordered_quantity + l.staged_quantity + l.packed_quantity;

/** The pending exceptions, and whether the caller may decide any of them. */
export function pending(o: SalesOrder): OrderException[] {
  return o.exceptions.filter((e) => e.status === "pending");
}

export function detailOf(e: OrderException): Record<string, string | number | boolean | null> {
  return (e.detail ?? {}) as unknown as Record<string, string | number | boolean | null>;
}

/** Rejecting needs a comment, and approving credit, licence or payment too (API rule). */
export function commentRequired(kinds: ExceptionKind[], decision: "approve" | "reject"): boolean {
  return (
    decision === "reject" || kinds.some((k) => k === "credit" || k === "licence" || k === "payment")
  );
}

// ------------------------------------------------------------------- backorders (O6)

export interface BackordersSearch {
  q?: string;
  branch?: string;
  arrived?: boolean;
}

export function backordersSearch(s: Record<string, unknown>): BackordersSearch {
  return {
    q: typeof s.q === "string" && s.q.trim() ? s.q : undefined,
    branch: typeof s.branch === "string" && s.branch ? s.branch : undefined,
    arrived: s.arrived === true || s.arrived === "true" ? true : undefined,
  };
}

/** The backorder rows the filters keep: text matches order, customer or product. */
export function filterBackorders<
  T extends {
    order_reference: string;
    customer_name: string;
    customer_code: string;
    sku_label: string;
    stock_code: string;
    available_units: number;
  },
>(rows: T[], f: BackordersSearch): T[] {
  const q = f.q?.trim().toLowerCase();
  return rows.filter(
    (r) =>
      (!f.arrived || r.available_units > 0) &&
      (!q ||
        [r.order_reference, r.customer_name, r.customer_code, r.sku_label, r.stock_code].some((x) =>
          x.toLowerCase().includes(q),
        )),
  );
}

// ------------------------------------------------------------------- sharing

/** The document's title: a draft is a quotation at today's prices (BD-57). */
export function documentTitle(o: SalesOrder): string {
  return o.status === "draft" ? "Quotation" : "Order confirmation";
}

/** The WhatsApp message: number, customer, lines, total, delivery (design O4). A plain
 *  customer's (BD-58) names no Medina site: "Ready for collection". */
export function whatsappText(o: SalesOrder, plain = false): string {
  const draft = o.status === "draft";
  const lines = o.lines
    .filter((l) => l.quantity - l.cancelled_quantity > 0)
    .map((l, i) => {
      const pl = o.preview?.lines.find((x) => x.line_no === l.line_no);
      const price = draft ? (pl?.unit_price ?? null) : (l.unit_price ?? null);
      const units = l.quantity - l.cancelled_quantity;
      const amount = lineAmount(price, units);
      return `${i + 1}. ${l.sku_label} × ${units} ${l.unit_code}${
        amount ? ` = ${formatKes(amount)}` : ""
      }`;
    });
  const when =
    o.fulfilment === "collect"
      ? plain
        ? "Ready for collection"
        : `Collect at ${o.site.name}`
      : `Deliver to ${o.delivery?.label ?? "your address"}${
          o.requested_delivery_on ? ` on ${o.requested_delivery_on}` : ""
        }`;
  return [
    `${documentTitle(o)} ${o.reference} · ${o.customer_name}`,
    ...lines,
    `VAT ${formatKes(o.vat)}`,
    `Total incl. VAT ${formatKes(o.total_with_vat)}${draft ? " (today's prices)" : ""}`,
    when,
  ].join("\n");
}

/** A wa.me link with the text; with a phone, to that number (Kenyan 07… → 2547…). */
export function whatsappLink(text: string, phone?: string | null): string {
  const digits = (phone ?? "").replace(/\D/g, "");
  const number = digits.startsWith("0") ? `254${digits.slice(1)}` : digits;
  return `https://wa.me/${number}?text=${encodeURIComponent(text)}`;
}
