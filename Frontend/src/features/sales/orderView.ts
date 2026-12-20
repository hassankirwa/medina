//! The unified Sales screens' rules (plan `sales-module-unified` phase 1, designs U5, U6 and the
//! new Sales orders table): which ⋯ actions a row offers for its status and the user's rights,
//! the detail's title, channel chip, stepper and status summary, and the customer's contact.
//! Pure, so it is unit-tested. The API enforces every rule; these only decide what to show.

import type { Schemas } from "../../api/client";
import { formatKes } from "../products/priceMath";
import type { OrderChannel, OrderStatus, SalesOrder, SalesOrderSummary } from "./api";
import { mayChangeDelivery } from "./orderEntry";
import { awaitingPayment, CHANNEL_LABEL } from "./orders";

// ------------------------------------------------------------------- row actions

export type RowAction =
  "view" | "call" | "email" | "whatsapp" | "edit" | "review" | "delivery" | "summary" | "cancel";

export const ROW_ACTION_LABEL: Record<RowAction, string> = {
  view: "View order",
  call: "Call customer",
  email: "Email customer",
  whatsapp: "WhatsApp customer",
  edit: "Edit draft",
  review: "Review & confirm",
  delivery: "Edit delivery address",
  summary: "Download order summary",
  cancel: "Cancel order",
};

/** What the user may do at the order's selling site. */
export interface RowRights {
  /** `sales.order.create` there: edit and confirm drafts, cancel them. */
  create: boolean;
  /** `sales.order.confirm` there: confirm again, cancel confirmed orders. */
  confirm: boolean;
  /** Works the call desk (`sales.callback.manage` somewhere). */
  calls: boolean;
}

/** The customer's email and phone, once loaded; undefined while loading. */
export interface Reach {
  email: string | null;
  phone: string | null;
}

type RowOrder = Pick<
  SalesOrderSummary,
  "status" | "hold_expires_at" | "backordered_lines" | "pending_exceptions"
>;

/** Awaiting approval and its 4-hour hold has run out: it must be confirmed again. */
export function holdRanOut(o: Pick<RowOrder, "status" | "hold_expires_at">, now: Date): boolean {
  return (
    o.status === "awaiting_approval" &&
    !!o.hold_expires_at &&
    new Date(o.hold_expires_at).getTime() <= now.getTime()
  );
}

/** Whether the order may still have open quantities to cancel (the list has no line detail:
 *  dispatched and partly delivered orders only when a line still waits for stock). */
function mayHaveOpen(o: RowOrder): boolean {
  switch (o.status) {
    case "draft":
    case "awaiting_approval":
    case "confirmed":
    case "picking":
    case "packed":
      return true;
    case "dispatched":
    case "partly_delivered":
      return o.backordered_lines > 0;
    default:
      return false;
  }
}

/** The ⋯ menu of a Sales orders row, in display order. Mirrors the detail page's own rules
 *  (OrderPage): a draft is edited, confirmed and cancelled by its creator's right; a placed
 *  order is confirmed again or cancelled by the confirm right. */
export function rowActions(
  o: RowOrder,
  rights: RowRights,
  reach: Reach | undefined,
  now: Date = new Date(),
): RowAction[] {
  const draft = o.status === "draft";
  const out: RowAction[] = ["view"];
  if (rights.calls && o.status !== "cancelled") out.push("call");
  if (reach?.email) out.push("email");
  if (reach?.phone) out.push("whatsapp");
  if (draft && rights.create) out.push("edit", "review");
  if (holdRanOut(o, now) && rights.confirm) out.push("review");
  // Until it is on a delivery run: the detail page checks that and says so.
  if (!holdRanOut(o, now) && mayChangeDelivery({ status: o.status }, rights)) out.push("delivery");
  out.push("summary");
  const mayWrite = draft ? rights.create : rights.confirm;
  if (o.status !== "cancelled" && mayHaveOpen(o) && mayWrite) out.push("cancel");
  return out;
}

/** "Order SO-00042 · Coast Care Pharmacy · Total KES 4,340.00 excl. VAT": the email subject and the
 *  start of the WhatsApp text. */
export function orderLine(o: Pick<SalesOrderSummary, "reference" | "customer_name" | "total">) {
  return `Order ${o.reference} · ${o.customer_name}${o.total ? ` · Total ${formatKes(o.total)} excl. VAT` : ""}`;
}

export function mailtoLink(
  email: string,
  o: Pick<SalesOrderSummary, "reference" | "customer_name" | "total">,
) {
  const subject = `Your order ${o.reference}`;
  const body = `${orderLine(o)}\n\nMedina Remedies`;
  return `mailto:${email}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(body)}`;
}

// ------------------------------------------------------------------- the customer

type Contact = Schemas["CustomerContactDto"];

/** The contact to speak to: the primary one, else the first; email and phone from it, else
 *  from any contact that has one. */
export function reachOf(contacts: Contact[]): Reach & { name: string | null } {
  const primary = contacts.find((c) => c.is_primary) ?? contacts[0];
  const email = primary?.email || contacts.find((c) => c.email)?.email || null;
  const phone = primary?.phone || contacts.find((c) => c.phone)?.phone || null;
  return { name: primary?.name ?? null, email, phone };
}

/** "Coast Care Pharmacy" → "CC"; "uhuru" → "U". */
export function initials(name: string): string {
  const words = name
    .split(/\s+/)
    .map((w) => w.replace(/[^\p{L}\p{N}]/gu, ""))
    .filter(Boolean);
  return words
    .slice(0, 2)
    .map((w) => w[0]!.toUpperCase())
    .join("");
}

// ------------------------------------------------------------------- the detail (U5, U6)

export const ORDER_TITLE: Record<OrderStatus, string> = {
  draft: "Draft order",
  awaiting_approval: "Awaiting approval",
  confirmed: "Order confirmed",
  picking: "Order being picked",
  packed: "Order packed",
  dispatched: "Order dispatched",
  partly_delivered: "Partly delivered",
  delivered: "Order delivered",
  cancelled: "Order cancelled",
};

/** "WhatsApp · Manual entry", "Phone · Call desk", "Walk-in · Counter". */
export function channelEntry(channel: OrderChannel, sourceReference?: string | null): string {
  const how =
    channel === "walk_in"
      ? "Counter"
      : channel === "phone" && /^CALL-/i.test(sourceReference ?? "")
        ? "Call desk"
        : "Manual entry";
  return `${CHANNEL_LABEL[channel]} · ${how}`;
}

export type StepState = "done" | "current" | "todo";
export type Tone = "success" | "info" | "warning" | "danger" | "muted";

export interface Progress {
  /** The stepper, from Confirmed to Delivered; null before confirmation or when cancelled. */
  steps: Array<{ key: string; label: string; state: StepState }> | null;
  /** Shown instead of the stepper. */
  banner: { tone: Tone; title: string; text: string } | null;
  /** The Status summary card's one line. */
  summary: { tone: Tone; text: string };
}

type ProgressOrder = Pick<SalesOrder, "status" | "hold_expired" | "cancel_reason"> & {
  lines: Array<Pick<SalesOrder["lines"][number], "reserved_quantity" | "backordered_quantity">>;
};

const RANK: Record<OrderStatus, number> = {
  draft: -1,
  awaiting_approval: -1,
  cancelled: -1,
  confirmed: 1,
  picking: 2,
  packed: 2,
  dispatched: 3,
  partly_delivered: 4,
  delivered: 5,
};

/** Designs U5/U6: Confirmed → Awaiting allocation | Allocated → Picking → Dispatched →
 *  Delivered, from the order's status. Delivery is straight from the source warehouse to the
 *  customer: no branch step. A line still waiting for stock is "awaiting allocation". */
export function orderProgress(o: ProgressOrder): Progress {
  const waiting = o.lines.some((l) => l.backordered_quantity > 0);
  const reserved = o.lines.some((l) => l.reserved_quantity > 0);
  if (o.status === "draft")
    return {
      steps: null,
      banner: {
        tone: "info",
        title: "Draft · not confirmed yet",
        text: "Prices are today's until the order is confirmed. Review & confirm to reserve the stock.",
      },
      summary: { tone: "muted", text: "Draft · no stock reserved" },
    };
  if (o.status === "awaiting_approval")
    return o.hold_expired
      ? {
          steps: null,
          banner: {
            tone: "warning",
            title: "The hold ran out",
            text: "The 4-hour hold ran out before the approval. Confirm the order again to hold stock and ask anew.",
          },
          summary: { tone: "warning", text: "Hold ran out · confirm again" },
        }
      : awaitingPayment(o)
        ? {
            steps: null,
            banner: {
              tone: "warning",
              title: "Awaiting payment",
              text: "This customer pays first. Stock is held while finance confirms the order is paid in full; then it goes to the warehouse.",
            },
            summary: { tone: "warning", text: "Stock held · Awaiting payment" },
          }
        : {
            steps: null,
            banner: {
              tone: "warning",
              title: "Waiting for approval",
              text: "Stock is held while a price, credit or licence exception waits for a decision.",
            },
            summary: { tone: "warning", text: "Stock held · Awaiting approval" },
          };
  if (o.status === "cancelled")
    return {
      steps: null,
      banner: {
        tone: "danger",
        title: "Order cancelled",
        text: o.cancel_reason
          ? `Reason: ${o.cancel_reason}`
          : "Reserved stock went back on the shelf.",
      },
      summary: { tone: "danger", text: "Cancelled" },
    };

  const r = RANK[o.status];
  const state = (at: number): StepState => (r > at ? "done" : r === at ? "current" : "todo");
  const allocating = o.status === "confirmed" && waiting;
  const steps = [
    { key: "confirmed", label: "Confirmed", state: "done" as StepState },
    {
      key: "allocation",
      label: allocating ? "Awaiting allocation" : "Allocated",
      state: state(1),
    },
    { key: "picking", label: o.status === "packed" ? "Packed" : "Picking", state: state(2) },
    { key: "dispatched", label: "Dispatched", state: state(3) },
    {
      key: "delivered",
      label: o.status === "partly_delivered" ? "Partly delivered" : "Delivered",
      state: o.status === "delivered" ? ("done" as StepState) : r === 4 ? "current" : "todo",
    },
  ];
  const summary: Progress["summary"] =
    o.status === "confirmed"
      ? waiting
        ? {
            tone: "warning",
            text: reserved ? "Stock reserved · Awaiting allocation" : "Awaiting allocation",
          }
        : { tone: "success", text: "Stock reserved · Allocated" }
      : o.status === "picking"
        ? { tone: "info", text: "Picking in the warehouse" }
        : o.status === "packed"
          ? { tone: "info", text: "Packed · ready to dispatch" }
          : o.status === "dispatched"
            ? { tone: "info", text: "On the way to the customer" }
            : o.status === "partly_delivered"
              ? { tone: "warning", text: "Partly delivered" }
              : { tone: "success", text: "Delivered" };
  return { steps, banner: null, summary };
}

// ------------------------------------------------------------------- list search

/** The page's orders matching the search text: number, customer, reference or creator. */
export function matchOrders<
  T extends Pick<
    SalesOrderSummary,
    "reference" | "customer_name" | "customer_code" | "source_reference" | "created_by_name"
  >,
>(items: T[], q: string | undefined): T[] {
  const t = q?.trim().toLowerCase();
  if (!t) return items;
  return items.filter((o) =>
    [
      o.reference,
      o.customer_name,
      o.customer_code,
      o.source_reference ?? "",
      o.created_by_name,
    ].some((v) => v.toLowerCase().includes(t)),
  );
}
