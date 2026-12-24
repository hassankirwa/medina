//! Inventory module rules the screens share (plan `inventory-module`): labels for posting
//! kinds, where a posting's source document lives, the Movements filters in the URL, and
//! small sums.

import type { Schemas } from "../../api/client";
import type { ProductListItem, ProductStockStatus } from "../products/stockApi";
import { STOCK_FILTERS } from "../products/stockLabels";

export type PostingKind = Schemas["PostingKindDto"];

export const POSTING_KINDS: PostingKind[] = [
  "receipt",
  "issue",
  "bucket_move",
  "adjustment",
  "count",
  "reversal",
  "transfer_dispatch",
  "transit_release",
  "transfer_receipt",
  "sales_pick",
  "sales_dispatch",
  "sales_delivery",
  "delivery_return",
  "pick_return",
  "bin_move",
];

export const KIND_LABEL: Record<PostingKind, string> = {
  receipt: "Goods received",
  issue: "Issued",
  bucket_move: "Status change",
  adjustment: "Adjustment",
  count: "Stock count",
  reversal: "Reversal",
  transfer_dispatch: "Transfer sent",
  transit_release: "Transfer released",
  transfer_receipt: "Transfer received",
  sales_pick: "Picked for order",
  sales_dispatch: "Dispatched",
  sales_delivery: "Delivered",
  delivery_return: "Delivery return",
  pick_return: "Pick returned",
  bin_move: "Moved between bins",
};

/** Stock in: green; stock out: red; moves within the site: blue. */
export const KIND_TONE: Record<PostingKind, string> = {
  receipt: "bg-success-50 text-success",
  transfer_receipt: "bg-success-50 text-success",
  transit_release: "bg-success-50 text-success",
  delivery_return: "bg-success-50 text-success",
  pick_return: "bg-info-50 text-brand-700",
  issue: "bg-danger-50 text-danger",
  transfer_dispatch: "bg-danger-50 text-danger",
  sales_dispatch: "bg-danger-50 text-danger",
  sales_delivery: "bg-danger-50 text-danger",
  sales_pick: "bg-info-50 text-brand-700",
  bucket_move: "bg-info-50 text-brand-700",
  bin_move: "bg-info-50 text-brand-700",
  adjustment: "bg-warning-50 text-warning",
  count: "bg-warning-50 text-warning",
  reversal: "bg-line/60 text-ink-muted",
};

export function isPostingKind(v: unknown): v is PostingKind {
  return typeof v === "string" && (POSTING_KINDS as string[]).includes(v);
}

/** A `YYYY-MM-DD` date, or nothing. */
export function isoDate(v: unknown): string | undefined {
  return typeof v === "string" && /^\d{4}-\d{2}-\d{2}$/.test(v) && !Number.isNaN(Date.parse(v))
    ? v
    : undefined;
}

export interface MovementsSearch {
  branch?: string;
  kind?: PostingKind;
  sku?: string;
  from?: string;
  to?: string;
}

export function movementsSearch(s: Record<string, unknown>): MovementsSearch {
  const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : undefined);
  const from = isoDate(s.from);
  const to = isoDate(s.to);
  return {
    branch: str(s.branch),
    kind: isPostingKind(s.kind) ? s.kind : undefined,
    sku: str(s.sku),
    from,
    // A range that ends before it starts is dropped rather than answering nothing.
    to: from && to && to < from ? undefined : to,
  };
}

export interface StockSearch {
  status?: ProductStockStatus;
  branch?: string;
  category?: string;
  q?: string;
}

export function isStockStatus(v: unknown): v is ProductStockStatus {
  return typeof v === "string" && (STOCK_FILTERS as readonly string[]).includes(v);
}

/** Stock held but not for sale (quarantine, damaged, expired): on hand less sellable. */
export function offSale(p: Pick<ProductListItem, "on_hand" | "usable">): number | null {
  if (p.on_hand == null || p.usable == null) return null;
  return Math.max(0, p.on_hand - p.usable);
}

export type PostingDocument = Schemas["PostingDocumentDto"];

/** Where the document behind a posting opens, when the app has a screen for it. A posting
 *  that is one part of a document (a stock count's) names the document itself. */
export function sourceLink(
  sourceType: string,
  sourceId: string,
  document?: PostingDocument | null,
):
  | { to: "/procurement/receipts/$receiptId"; params: { receiptId: string } }
  | { to: "/inventory/transfers/$transferId"; params: { transferId: string } }
  | { to: "/inventory/stock-take/$countId"; params: { countId: string } }
  | undefined {
  if (document?.kind === "stock_count")
    return { to: "/inventory/stock-take/$countId", params: { countId: document.id } };
  if (sourceType === "goods_receipt")
    return { to: "/procurement/receipts/$receiptId", params: { receiptId: sourceId } };
  // Resolutions carry their own id, not the transfer's.
  if (["transfer_dispatch", "transfer_release", "transfer_receipt"].includes(sourceType))
    return { to: "/inventory/transfers/$transferId", params: { transferId: sourceId } };
  return undefined;
}

/** "Today", "Yesterday" or the date, for the Movements day groups. */
export function dayLabel(day: string, today: string): string {
  if (day === today) return "Today";
  const y = new Date(`${today}T00:00:00`);
  y.setDate(y.getDate() - 1);
  const yesterday = `${y.getFullYear()}-${String(y.getMonth() + 1).padStart(2, "0")}-${String(y.getDate()).padStart(2, "0")}`;
  if (day === yesterday) return "Yesterday";
  return new Intl.DateTimeFormat("en-KE", { dateStyle: "medium" }).format(
    new Date(`${day}T00:00:00`),
  );
}
