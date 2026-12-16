//! Order entry's rules (plan `sales-module-unified` phases 2–3, designs U1–U4): which header the
//! one order-entry page shows (an incoming call, a callback or outgoing call, an email or
//! WhatsApp entered by hand, or a plain order), the call bar's clock, the current order's
//! totals (no discounts, BD-47: Subtotal → Total), pack and stock wording in the order unit,
//! the people a sale may be credited to, the incoming caller's number, the order's event
//! labels, and when the delivery may still change. Pure, so it is unit-tested. The API enforces
//! every rule; these only decide what to show.

import type { Schemas } from "../../api/client";
import { fromMicro, toMicro } from "../products/priceMath";
import type { OrderChannel, OrderStatus } from "./api";
import { CHANNEL_LABEL, EXCEPTION_LABEL, type Activity } from "./orders";

// ------------------------------------------------------------------- the mode

/** The page's header: a live incoming call (U2), a callback or other outgoing call (U3), an
 *  email or WhatsApp order typed in by hand (U4), or a plain order (walk-in, other, phone
 *  without a call on the desk). */
export type EntryMode = "incoming" | "callback" | "email" | "whatsapp" | "manual";

export function entryMode(
  channel: OrderChannel,
  call?: Pick<Schemas["CallDto"], "direction" | "status"> | null,
): EntryMode {
  if (call && call.status === "in_progress")
    return call.direction === "inbound" ? "incoming" : "callback";
  if (channel === "email") return "email";
  if (channel === "whatsapp") return "whatsapp";
  return "manual";
}

/** The page title: "New sales order", "Callback order", "Email order" … */
export function entryTitle(
  mode: EntryMode,
  o: { channel: OrderChannel; callback?: boolean; reference?: string | null },
): string {
  switch (mode) {
    case "incoming":
      return "New sales order";
    case "callback":
      return o.callback ? "Callback order" : "Outgoing call order";
    case "email":
      return "Email order";
    case "whatsapp":
      return "WhatsApp order";
    case "manual":
      return o.reference
        ? `Edit ${o.reference}`
        : o.channel === "walk_in"
          ? "Walk-in sale"
          : "New order";
  }
}

/** The channel chip: "Phone · Incoming call", "Email · Manual entry", "Walk-in · Counter". */
export function entryChip(mode: EntryMode, channel: OrderChannel): string {
  switch (mode) {
    case "incoming":
      return "Phone · Incoming call";
    case "callback":
      return "Phone · Outgoing call";
    default:
      return `${CHANNEL_LABEL[channel]} · ${channel === "walk_in" ? "Counter" : "Manual entry"}`;
  }
}

/** What the reference is called in the provenance card. */
export function referenceLabel(channel: OrderChannel): string {
  return channel === "email"
    ? "Email reference"
    : channel === "whatsapp"
      ? "Message reference"
      : channel === "phone"
        ? "Caller's phone"
        : "Reference";
}

// ------------------------------------------------------------------- the call bar

/** 204 → "03:24"; 3725 → "1:02:05". Never negative. */
export function callClock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const two = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${two(m)}:${two(s % 60)}` : `${two(m)}:${two(s % 60)}`;
}

/** "0712 000 412", "+254712000412", "254 712-000-412" → "+254 712 000 412"; anything else as
 *  typed. */
export function displayPhone(raw: string | null | undefined): string {
  const t = (raw ?? "").trim();
  const d = t.replace(/\D/g, "");
  const national = d.startsWith("254") ? d.slice(3) : d.startsWith("0") ? d.slice(1) : d;
  if (!/^[17]\d{8}$/.test(national) || !/^[+\d .\-()]+$/.test(t)) return t;
  return `+254 ${national.slice(0, 3)} ${national.slice(3, 6)} ${national.slice(6)}`;
}

/** A Kenyan line shown on screen during a call, as the designs do: "0712 000 412" →
 *  "+254 7XX XXX 412" (the network digit and last three only); anything else as typed. */
export function maskedPhone(raw: string | null | undefined): string {
  const shown = displayPhone(raw);
  const m = /^\+254 (\d)(\d\d) (\d{3}) (\d{3})$/.exec(shown);
  return m ? `+254 ${m[1]}XX XXX ${m[4]}` : shown;
}

/** Whether two numbers are the same Kenyan line (ignoring +254 / 0 and spacing). */
export function samePhone(a: string | null | undefined, b: string | null | undefined): boolean {
  const n = (v: string | null | undefined) => {
    const d = (v ?? "").replace(/\D/g, "");
    return d.startsWith("254") ? d.slice(3) : d.startsWith("0") ? d.slice(1) : d;
  };
  const x = n(a);
  return x.length >= 6 && x === n(b);
}

// ------------------------------------------------------------------- the current order

/** Subtotal and total of the lines' amounts (no discounts: they are the same). `complete` is
 *  false while a line has no price yet. */
export function orderTotals(amounts: Array<string | null | undefined>): {
  subtotal: string;
  total: string;
  complete: boolean;
} {
  const sum = amounts.reduce<bigint>((n, v) => n + (toMicro(v) ?? 0n), 0n);
  const text = fromMicro(sum, 2);
  return { subtotal: text, total: text, complete: amounts.every((a) => toMicro(a) != null) };
}

const plural = (n: number, word: string) =>
  n === 1 ? word : /(s|x|ch|sh)$/.test(word) ? `${word}es` : `${word}s`;

/** "100 tablets / box"; a unit of one base unit is just its name ("inhaler"). */
export function packLabel(baseUnit: string, perUnit: number, unitCode: string): string {
  if (perUnit <= 1) return unitCode || baseUnit;
  return `${perUnit} ${plural(perUnit, baseUnit)} / ${unitCode}`;
}

/** Whole order units in a quantity of base units: 22,000 tablets at 100 a box → 220. */
export function inUnits(base: number | null | undefined, perUnit: number): number {
  return Math.max(0, Math.floor((base ?? 0) / Math.max(1, perUnit)));
}

/** "220 boxes", "1 box". */
export function unitCount(n: number, unitCode: string): string {
  return `${n.toLocaleString("en-KE")} ${plural(n, unitCode)}`;
}

/** The stepper: whole units from 1 to 1,000,000. */
export function step(quantity: string, by: number): string {
  const n = Number.parseInt(quantity, 10);
  const next = (Number.isFinite(n) ? n : 0) + by;
  return String(Math.min(1_000_000, Math.max(1, next)));
}

// ------------------------------------------------------------------- people

export interface Person {
  id: string;
  name: string;
}

/** The people a sale may be credited to or an order received by: the user first, then the
 *  organization's members when the user may list them, else the salespeople seen on orders.
 *  The chosen one is kept even when not in either list. */
export function people(
  me: Person,
  members: Person[] | undefined,
  seen: Array<{ id?: string | null; name?: string | null }>,
  chosen: Array<{ id?: string | null; name?: string | null }> = [],
): Person[] {
  const out: Person[] = [me];
  const add = (p: { id?: string | null; name?: string | null }) => {
    if (p.id && p.name && !out.some((x) => x.id === p.id)) out.push({ id: p.id, name: p.name });
  };
  (members ?? seen).forEach(add);
  chosen.forEach(add);
  return [out[0]!, ...out.slice(1).sort((a, b) => a.name.localeCompare(b.name))];
}

// ------------------------------------------------------------------- after confirmation

const DELIVERY_STATES: OrderStatus[] = ["awaiting_approval", "confirmed", "picking", "packed"];

/** The delivery may change after confirmation until the order is on a delivery run. The API
 *  says so on the order (`can_change_delivery`); a list row only knows the status and rights. */
export function mayChangeDelivery(
  o: { status: OrderStatus; can_change_delivery?: boolean | null },
  rights?: { create: boolean; confirm: boolean },
): boolean {
  if (o.can_change_delivery != null) return o.can_change_delivery;
  return DELIVERY_STATES.includes(o.status) && !!rights && (rights.create || rights.confirm);
}

// ------------------------------------------------------------------- event history

export const EVENT_LABEL: Record<string, string> = {
  "sales.order.created": "Order created",
  "sales.order.updated": "Draft updated",
  "sales.order.confirmed": "Order confirmed",
  "sales.order.approved": "Order approved",
  "sales.order.exception_approved": "Exception approved",
  "sales.order.exception_rejected": "Exception rejected",
  "sales.order.cancelled": "Order cancelled",
  "sales.order.line_cancelled": "Line cancelled",
  "sales.order.hold_extended": "Reservation extended",
  "sales.order.backorder_allocated": "Backorder allocated",
  "sales.order.delivery_changed": "Delivery changed",
  "sales.order.attachment_added": "File attached",
  "sales.order.packed": "Order packed",
  "sales.order.pack_sent_back": "Pack sent back",
  "sales.order.handed_over": "Handed over at the counter",
  "sales.order.dispatched": "Order dispatched",
  "inventory.reservation.reserved": "Stock reserved",
  "inventory.reservation.released": "Reserved stock released",
  "inventory.reservation.extended": "Reservation extended",
  "inventory.reservation.consumed": "Reserved stock picked",
};

/** "Order confirmed"; an action without a label shows as recorded. */
export function eventLabel(action: string): string {
  return EVENT_LABEL[action] ?? action;
}

type EventIn = Pick<Schemas["OrderEventDto"], "action" | "actor_name" | "reason" | "occurred_at">;
type DecisionIn = Pick<
  Schemas["OrderExceptionDto"],
  "kind" | "status" | "decided_at" | "decided_by_name"
>;

/** The event history, oldest first: a decision names what was decided ("Price override
 *  approved by Daniel Ouma", from the order's exceptions); other events read "Order confirmed ·
 *  Amina Yusuf". */
export function eventItems(events: EventIn[], exceptions: DecisionIn[]): Activity[] {
  return events.map((e) => {
    const decided = /exception_(approved|rejected)$/.exec(e.action)?.[1];
    const x = decided
      ? exceptions
          .filter((d) => d.status === decided && d.decided_at)
          .sort(
            (a, b) =>
              Math.abs(Date.parse(a.decided_at!) - Date.parse(e.occurred_at)) -
              Math.abs(Date.parse(b.decided_at!) - Date.parse(e.occurred_at)),
          )[0]
      : undefined;
    const who = e.actor_name ?? x?.decided_by_name ?? null;
    const text = x
      ? `${EXCEPTION_LABEL[x.kind]} ${decided} by ${who ?? "someone"}`
      : `${eventLabel(e.action)}${who ? ` · ${who}` : ""}`;
    return { at: e.occurred_at, text, detail: e.reason ?? null };
  });
}

// ------------------------------------------------------------------- attachments

const ATTACH_TYPES = ["application/pdf", "image/png", "image/jpeg", "image/webp"];
const ATTACH_MAX = 10 * 1024 * 1024;
/** PDF, PNG, JPEG or WebP up to 10 MB (the API reads the type from the bytes and says again). */
export function attachmentProblem(file: { name: string; type: string; size: number }) {
  const typed = ATTACH_TYPES.includes(file.type) || /\.(pdf|png|jpe?g|webp)$/i.test(file.name);
  if (!typed) return `${file.name}: attach a PDF, PNG, JPEG or WebP file.`;
  if (file.size > ATTACH_MAX) return `${file.name}: larger than 10 MB.`;
  if (file.size === 0) return `${file.name}: the file is empty.`;
  return null;
}
