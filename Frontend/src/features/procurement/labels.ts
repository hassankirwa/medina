//! Words and colours for procurement states.

import type { IssueMethod, OrderStatus, Receipt, Supplier } from "./api";

export const ORDER_STATUSES: OrderStatus[] = [
  "draft",
  "submitted",
  "approved",
  "issued",
  "partially_received",
  "received",
  "cancelled",
  "closed",
];

export const ORDER_STATUS_LABEL: Record<OrderStatus, string> = {
  draft: "Draft",
  submitted: "Awaiting approval",
  approved: "Approved",
  issued: "Sent to supplier",
  partially_received: "Part received",
  received: "Received",
  cancelled: "Cancelled",
  closed: "Closed",
};

export const ORDER_STATUS_TONE: Record<OrderStatus, string> = {
  draft: "bg-info-50 text-brand-700",
  submitted: "bg-warning-50 text-warning",
  approved: "bg-success-50 text-success",
  issued: "bg-brand-50 text-brand-700",
  partially_received: "bg-warning-50 text-warning",
  received: "bg-success-50 text-success",
  cancelled: "bg-line/60 text-ink-muted",
  closed: "bg-line/60 text-ink-muted",
};

/** Orders that are a document for the supplier: approved onward, never cancelled. */
export const DOCUMENTED: OrderStatus[] = [
  "approved",
  "issued",
  "partially_received",
  "received",
  "closed",
];

/** Orders goods can still arrive against. */
export const RECEIVABLE: OrderStatus[] = ["issued", "partially_received"];

export const RECEIPT_STATUS_LABEL: Record<Receipt["status"], string> = {
  draft: "Draft",
  posted: "Posted",
};

export const RECEIPT_STATUS_TONE: Record<Receipt["status"], string> = {
  draft: "bg-info-50 text-brand-700",
  posted: "bg-success-50 text-success",
};

export const ISSUE_METHOD_LABEL: Record<IssueMethod, string> = {
  email: "Email",
  phone: "Phone call",
  whatsapp: "WhatsApp",
  in_person: "In person",
  portal: "Supplier portal",
  other: "Other",
};

export function supplierState(s: Supplier): { label: string; tone: string } {
  if (!s.active) return { label: "Inactive", tone: "bg-line/60 text-ink-muted" };
  if (s.blocked) return { label: "Blocked", tone: "bg-danger-50 text-danger" };
  return { label: "Active", tone: "bg-success-50 text-success" };
}

export function orderNumber(n: number): string {
  return `PO-${String(n).padStart(5, "0")}`;
}

export function receiptNumber(n: number): string {
  return `GRN-${String(n).padStart(5, "0")}`;
}

const kes = new Intl.NumberFormat("en-KE", { minimumFractionDigits: 2, maximumFractionDigits: 2 });

/** Money arrives as a decimal string; shown with two places, or a dash. */
export function money(v: string | null | undefined): string {
  if (v == null || v === "") return "—";
  const n = Number(v);
  return Number.isFinite(n) ? `KES ${kes.format(n)}` : v;
}

const count = new Intl.NumberFormat("en-KE");
export function qty(n: number): string {
  return count.format(n);
}

export function day(iso: string | null | undefined): string {
  if (!iso) return "—";
  const d = new Date(iso.length === 10 ? `${iso}T00:00:00` : iso);
  return Number.isNaN(d.getTime())
    ? iso
    : d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

/** An expiry as the pack shows it: "Sep 2028" for a month, "25 Sept 2028" for a day.
 *  Takes `YYYY-MM`, or `YYYY-MM-DD` with the precision the API stored. */
export function expiry(iso: string, precision?: "month" | "day" | string): string {
  const month = iso.length === 7 || precision === "month";
  if (!month) return day(iso);
  const d = new Date(`${iso.slice(0, 7)}-01T00:00:00`);
  return Number.isNaN(d.getTime())
    ? iso
    : d.toLocaleDateString("en-GB", { month: "short", year: "numeric" });
}

/** Today in the user's time zone as `YYYY-MM-DD`. */
export function today(): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}
