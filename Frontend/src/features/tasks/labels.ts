//! My Tasks wording (sales design X1, X1p): the type, the document's number, what is at stake,
//! how long it has waited, and the page that decides it. Pure, so it is unit-tested.

import type { Schemas } from "../../api/client";
import { isCollection } from "../products/labels";
import { formatKes } from "../products/priceMath";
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
  "quality_review",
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
  "payment_phone",
  "stopped_seller",
  "balance_hold",
  "refund",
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
  payment_phone: "Payment checker phone",
  stopped_seller: "Seller stopped: wrong payment codes",
  balance_hold: "Customer balance to confirm",
  refund: "Customer refund",
  quality_review: "QA sign-off to confirm",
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
      return n == null ? t.title : transferReference(n);
    case "purchase_order":
      return n == null ? t.title : orderNumber(n);
    case "quality_release":
    case "quality_review":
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
    case "payment_phone":
    case "stopped_seller":
    case "balance_hold":
    case "refund":
      return t.title;
    case "deliveries_to_invoice":
    case "sales_order":
      return n == null ? t.title : `SO-${pad(n, 5)}`;
    case "short_pick":
      return n == null ? t.title : `SO-${pad(n, 5)} line ${t.line_no ?? 1}`;
    case "delivery_run":
      return n == null ? t.title : `DR-${pad(n, 5)}`;
  }
}

/** What a refund waits for (`collection` of its task). */
const REFUND_STAGE: Record<string, string> = {
  prepare: "To prepare",
  approve: "To approve",
  small_cash: "Small cash refund to approve",
  send: "To send",
  hand_over: "Cash to hand over",
};

/** A second line under the document, when the title adds something the number does not. */
export function documentDetail(t: Task): string | null {
  switch (t.type) {
    case "price_change":
    case "price_agreement":
    case "quality_release":
    case "quality_review":
    case "short_pick":
    case "delivery_run":
      return t.title;
    case "credit_limit": {
      const n = t.number;
      return n == null ? null : `CLR-${pad(n, 5)}`;
    }
    case "refund":
      return REFUND_STAGE[t.collection ?? ""] ?? null;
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
      return `${p.exception_kind} exception: ${p.reason}`;
    case "reason":
      return p.text;
  }
}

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
  | { to: "/procurement/receipts/$receiptId"; params: { receiptId: string } }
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
  | { to: "/settings/payment-checker" }
  | { to: "/finance/refunds/$refundId"; params: { refundId: string } }
  | { to: "/sales/balance-holds/$holdId"; params: { holdId: string } }
  | { to: "/customers/$customerId"; params: { customerId: string } };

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
      return { to: "/inventory/transfers/$transferId", params: { transferId: t.document_id } };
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
    case "quality_review":
      return { to: "/procurement/receipts/$receiptId", params: { receiptId: t.document_id } };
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
    // The phone to approve, or the seller to let try again, are on the status page.
    case "payment_phone":
    case "stopped_seller":
      return { to: "/settings/payment-checker" };
    case "balance_hold":
      return { to: "/sales/balance-holds/$holdId", params: { holdId: t.document_id } };
    case "refund":
      return { to: "/finance/refunds/$refundId", params: { refundId: t.document_id } };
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
