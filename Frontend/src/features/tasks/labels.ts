//! My Tasks wording (sales design X1, X1p): the type, the document's number, what is at stake,
//! how long it has waited, and the page that decides it. Warehouse and receiving work (transfers
//! to dispatch, orders to pick, pack and send out, deliveries expected) opens where it is done. Pure, so it is unit-tested.

import type { Schemas } from "../../api/client";
import { isCollection } from "../products/labels";
import { formatKes } from "../products/priceMath";
import { formatDate } from "../products/stockLabels";
import { priceChangeNumber } from "../products/pricingLabels";
import { orderNumber, receiptNumber } from "../procurement/labels";
import { transferReference } from "../transfers/labels";

export type Task = Schemas["TaskDto"];
export type TaskType = Schemas["TaskTypeDto"];
export type StakePart = Schemas["StakePartDto"];
export type TaskView = "waiting" | "done";

export const TASK_TYPES: TaskType[] = [
  "credit_limit",
  "price_agreement",
  "price_change",
  "purchase_order",
  "transfer",
  "catalogue",
  "quality_release",
  "sales_order",
  "short_pick",
  "delivery_run",
  "supplier_bill",
  "payment_run",
  "manual_adjustment",
  "credit_note",
  "deliveries_to_invoice",
  "credit_hold",
  "broken_promise",
  "write_off",
  "vat_relief",
  "stock_count",
  "transfer_dispatch",
  "order_pick",
  "order_pack",
  "order_dispatch",
  "delivery_expected",
];

/** Work to do, not a decision: listed until it is done, never under "Done by me". */
export const WORK_TYPES: TaskType[] = [
  "transfer_dispatch",
  "order_pick",
  "order_pack",
  "order_dispatch",
  "delivery_expected",
];

export const TASK_TYPE_LABEL: Record<TaskType, string> = {
  price_change: "Price change",
  price_agreement: "Price agreement",
  credit_limit: "Credit limit change",
  transfer: "Branch transfer",
  purchase_order: "Purchase order",
  catalogue: "Catalogue review",
  quality_release: "Quality release",
  sales_order: "Sales order exception",
  short_pick: "Short pick",
  delivery_run: "Delivery run without outcome",
  supplier_bill: "Supplier bill",
  payment_run: "Payment run",
  manual_adjustment: "Manual adjustment",
  credit_note: "Credit note",
  deliveries_to_invoice: "Deliveries to invoice",
  credit_hold: "Credit hold",
  broken_promise: "Broken promise to pay",
  write_off: "Write-off",
  vat_relief: "VAT bad-debt relief",
  stock_count: "Stock count",
  transfer_dispatch: "Transfer to dispatch",
  order_pick: "Order to pick",
  order_pack: "Order to pack",
  order_dispatch: "Order to send out",
  delivery_expected: "Delivery expected",
};

export function isTaskType(v: unknown): v is TaskType {
  return typeof v === "string" && (TASK_TYPES as string[]).includes(v);
}

export function isTaskView(v: unknown): v is TaskView {
  return v === "waiting" || v === "done";
}

const pad = (n: number, w: number) => String(n).padStart(w, "0");

/** The document as the design names it: "PCR-00064", "AG-0003 amendment", "CUS-00118 Coast Care". */
export function documentLabel(t: Task): string {
  const n = t.number ?? null;
  switch (t.type) {
    case "price_change":
      return n == null ? t.title : priceChangeNumber(n);
    case "price_agreement":
      return `${n == null ? t.title : `AG-${pad(n, 4)}`} ${t.agreement_new ? "new" : "amendment"}`;
    case "credit_limit":
      return t.title;
    case "transfer":
    case "transfer_dispatch":
      return n == null ? t.title : transferReference(n);
    case "purchase_order":
    case "delivery_expected":
      return n == null ? t.title : orderNumber(n);
    case "quality_release":
      return n == null ? t.title : `${receiptNumber(n)} line ${t.line_no ?? 1}`;
    case "catalogue":
    case "supplier_bill":
    case "payment_run":
    case "manual_adjustment":
    case "credit_note":
    case "credit_hold":
    case "broken_promise":
    case "write_off":
    case "vat_relief":
    case "stock_count":
      return t.title;
    case "deliveries_to_invoice":
    case "sales_order":
    case "order_pick":
    case "order_pack":
    case "order_dispatch":
      return n == null ? t.title : `SO-${pad(n, 5)}`;
    case "short_pick":
      return n == null ? t.title : `SO-${pad(n, 5)} line ${t.line_no ?? 1}`;
    case "delivery_run":
      return n == null ? t.title : `DR-${pad(n, 5)}`;
  }
}

/** A second line under the document, when the title adds something the number does not. */
export function documentDetail(t: Task): string | null {
  switch (t.type) {
    case "price_change":
    case "price_agreement":
    case "quality_release":
    case "short_pick":
    case "delivery_run":
    case "order_pick":
    case "order_pack":
    case "order_dispatch":
    case "delivery_expected":
      return t.title;
    case "credit_limit": {
      const n = t.number;
      return n == null ? null : `CLR-${pad(n, 5)}`;
    }
    default:
      return null;
  }
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

function stakePart(p: StakePart, type: TaskType): string {
  switch (p.kind) {
    case "lines":
      return type === "delivery_run"
        ? plural(p.count, "stop") + " pending"
        : type === "deliveries_to_invoice"
          ? plural(p.count, "delivery", "deliveries")
          : plural(p.count, "line");
    case "below_minimum":
      return `${p.count} below minimum`;
    case "limit_change":
      return `${p.from == null ? "No limit" : formatKes(p.from)} → ${formatKes(p.to).replace(/^KES /, "")}`;
    case "total":
      return formatKes(p.amount);
    case "party":
      return p.name;
    case "route":
      return `${p.from} → ${p.to}`;
    case "quantity":
      return type === "short_pick"
        ? `${p.quantity} ${p.unit} short`
        : `${p.quantity} ${p.unit} in quarantine`;
    case "batch":
      return `batch ${p.lot}`;
    case "record":
      return p.record_type;
    case "order_exception":
      return p.exception_kind === "payment"
        ? "awaiting payment: finance confirms it is paid in full"
        : `${p.exception_kind} exception: ${p.reason}`;
    case "reason":
      return p.text;
    case "expected":
      return p.on ? `due ${formatDate(p.on)}` : "no date set";
    case "progress":
      return STAGE_LABEL[p.stage];
  }
}

const STAGE_LABEL: Record<Schemas["WorkStageDto"], string> = {
  picking_started: "picking started",
  sent_back: "sent back by the checker",
  on_run: "on a delivery run",
  collect: "customer collects",
};

/** "KES 100,000.00 → 130,000.00", "3 lines · 1 below minimum", "KES 412,600.00 · GSK Kenya". */
export function stakeText(t: Task): string {
  return t.stake.map((p) => stakePart(p, t.type)).join(" · ") || "—";
}

/** Whether a part needs the reader's attention (prices under the minimum). */
export function stakeWarns(t: Task): boolean {
  return t.stake.some((p) => p.kind === "below_minimum");
}

/** "18 min", "3 h", "1 d": how long the task has waited, or since the decision. */
export function age(at: string, now: Date = new Date()): string {
  const minutes = Math.max(0, Math.floor((now.getTime() - new Date(at).getTime()) / 60_000));
  if (minutes < 60) return `${Math.max(1, minutes)} min`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} h`;
  return `${Math.floor(hours / 24)} d`;
}

/** Where the task is decided; the agreement's page for an agreement's request. */
export type TaskLink =
  | { to: "/products/price-changes/$priceChangeId"; params: { priceChangeId: string } }
  | { to: "/customers/agreements/$agreementId"; params: { agreementId: string } }
  | { to: "/customers/credit/requests/$requestId"; params: { requestId: string } }
  | { to: "/inventory/transfers/$transferId"; params: { transferId: string } }
  | { to: "/inventory/stock-take/$countId"; params: { countId: string } }
  | { to: "/procurement/orders/$orderId"; params: { orderId: string } }
  | {
      to: "/products/catalogue/$collection/$recordId";
      params: { collection: Schemas["Collection"]; recordId: string };
    }
  | { to: "/procurement/quarantine" }
  | { to: "/sales/orders/$orderId/approval"; params: { orderId: string } }
  | { to: "/sales/orders/$orderId"; params: { orderId: string } }
  | { to: "/dispatch/runs/$runId"; params: { runId: string } }
  | { to: "/finance/bills/$billId"; params: { billId: string } }
  | { to: "/finance/payment-runs/$runId"; params: { runId: string } }
  | { to: "/finance/adjustments/$adjustmentId"; params: { adjustmentId: string } }
  | { to: "/finance/credit-notes/$creditNoteId"; params: { creditNoteId: string } }
  | { to: "/finance/write-offs/$writeOffId"; params: { writeOffId: string } }
  | { to: "/finance/invoices/ready" }
  | { to: "/customers/$customerId"; params: { customerId: string } }
  | { to: "/warehouse"; search: { site?: string } }
  | { to: "/warehouse/orders/$orderId/pack"; params: { orderId: string } }
  | { to: "/dispatch"; search: { site?: string } }
  | { to: "/procurement/receipts/new"; search: { order: string } };

export function taskLink(t: Task): TaskLink {
  switch (t.type) {
    case "price_change":
      return {
        to: "/products/price-changes/$priceChangeId",
        params: { priceChangeId: t.document_id },
      };
    case "price_agreement":
      return t.agreement_id
        ? { to: "/customers/agreements/$agreementId", params: { agreementId: t.agreement_id } }
        : {
            to: "/products/price-changes/$priceChangeId",
            params: { priceChangeId: t.document_id },
          };
    case "credit_limit":
      return { to: "/customers/credit/requests/$requestId", params: { requestId: t.document_id } };
    case "transfer":
    case "transfer_dispatch":
      return { to: "/inventory/transfers/$transferId", params: { transferId: t.document_id } };
    // Picking starts from the board (a pick list covers several orders); sending out, from
    // the Ready list.
    case "order_pick":
      return { to: "/warehouse", search: { site: t.branch?.id } };
    case "order_pack":
      return { to: "/warehouse/orders/$orderId/pack", params: { orderId: t.document_id } };
    case "order_dispatch":
      return { to: "/dispatch", search: { site: t.branch?.id } };
    case "delivery_expected":
      return { to: "/procurement/receipts/new", search: { order: t.document_id } };
    case "stock_count":
      return { to: "/inventory/stock-take/$countId", params: { countId: t.document_id } };
    case "purchase_order":
      return { to: "/procurement/orders/$orderId", params: { orderId: t.document_id } };
    case "catalogue":
      return t.collection && isCollection(t.collection)
        ? {
            to: "/products/catalogue/$collection/$recordId",
            params: { collection: t.collection, recordId: t.document_id },
          }
        : {
            to: "/products/catalogue/$collection/$recordId",
            params: { collection: "products", recordId: t.document_id },
          };
    case "quality_release":
      return { to: "/procurement/quarantine" };
    case "sales_order":
      return { to: "/sales/orders/$orderId/approval", params: { orderId: t.document_id } };
    case "short_pick":
      return { to: "/sales/orders/$orderId", params: { orderId: t.document_id } };
    case "delivery_run":
      return { to: "/dispatch/runs/$runId", params: { runId: t.document_id } };
    case "supplier_bill":
      return { to: "/finance/bills/$billId", params: { billId: t.document_id } };
    case "payment_run":
      return { to: "/finance/payment-runs/$runId", params: { runId: t.document_id } };
    case "manual_adjustment":
      return { to: "/finance/adjustments/$adjustmentId", params: { adjustmentId: t.document_id } };
    case "credit_note":
      return {
        to: "/finance/credit-notes/$creditNoteId",
        params: { creditNoteId: t.document_id },
      };
    case "deliveries_to_invoice":
      return { to: "/finance/invoices/ready" };
    // Credit control: the customer (document_id); a write-off opens its screen (F12).
    case "credit_hold":
    case "broken_promise":
      return { to: "/customers/$customerId", params: { customerId: t.document_id } };
    // VAT relief: document_id is the write-off the claim is on (finance gaps G4).
    case "write_off":
    case "vat_relief":
      return { to: "/finance/write-offs/$writeOffId", params: { writeOffId: t.document_id } };
  }
}

export const DECISION_LABEL: Record<Schemas["TaskDecisionDto"], string> = {
  approved: "Approved",
  rejected: "Rejected",
  released: "Released",
  held: "Held",
};

export const DECISION_TONE: Record<Schemas["TaskDecisionDto"], string> = {
  approved: "bg-success-50 text-success",
  released: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
  held: "bg-warning-50 text-warning",
};

/** Branch filter choices: only the branches whose tasks are listed, in the caller's order. */
export function branchChoices(
  tasks: Task[],
  branches: Array<{ id: string; name: string }>,
): Array<{ id: string; name: string }> {
  const ids = new Set(tasks.map((t) => t.branch?.id).filter(Boolean));
  const known = branches.filter((b) => ids.has(b.id));
  const extra = tasks
    .map((t) => t.branch)
    .filter((b): b is NonNullable<Task["branch"]> => !!b && !branches.some((x) => x.id === b.id));
  const seen = new Set<string>();
  return [...known, ...extra].filter((b) => !seen.has(b.id) && !!seen.add(b.id));
}
