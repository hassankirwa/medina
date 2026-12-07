//! Transfer words and rules the screens share (ADR 0014): status labels, the
//! step track, who may do what next, the batches a dispatch suggests (first
//! expiry first out) and the checks on a receipt before it is sent.

import type { Me } from "../../api/client";
import { div, mul, parseDec, sub, toFixed, unitCost } from "../products/pricingMath";
import { branchesWith, canAt } from "../products/stockAdjust";
import type { Transfer, TransferLine, TransferStatus, TransferStock } from "./api";

export const TRANSFER_STATUSES: TransferStatus[] = [
  "draft",
  "submitted",
  "approved",
  "dispatched",
  "received",
  "rejected",
  "cancelled",
];

export const STATUS_LABEL: Record<TransferStatus, string> = {
  draft: "Draft",
  submitted: "Awaiting approval",
  approved: "Ready to dispatch",
  dispatched: "In transit",
  received: "Received",
  rejected: "Rejected",
  cancelled: "Cancelled",
};

export const STATUS_TONE: Record<TransferStatus, string> = {
  draft: "bg-line/60 text-ink",
  submitted: "bg-info-50 text-brand-700",
  approved: "bg-brand-100 text-brand-700",
  dispatched: "bg-warning-50 text-warning",
  received: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
  cancelled: "bg-line/60 text-ink-muted",
};

export function isTransferStatus(v: unknown): v is TransferStatus {
  return TRANSFER_STATUSES.includes(v as TransferStatus);
}

/** "TR-00042". */
export function transferReference(n: number): string {
  return `TR-${String(n).padStart(5, "0")}`;
}

export interface Step {
  label: string;
  state: "done" | "current" | "todo" | "stopped";
}

const TRACK: Array<[TransferStatus, string]> = [
  ["draft", "Draft"],
  ["submitted", "Submitted"],
  ["approved", "Approved"],
  ["dispatched", "Dispatched"],
  ["received", "Received"],
];

/** The step track: done up to the status; a rejected or cancelled transfer stops there. */
export function transferSteps(t: Pick<Transfer, "status" | "submitted_at" | "decided_at">): Step[] {
  if (t.status === "rejected" || t.status === "cancelled") {
    // Stopped after the last step it reached.
    const reached = t.decided_at && t.status === "cancelled" ? 2 : t.submitted_at ? 1 : 0;
    return [
      ...TRACK.slice(0, reached + 1).map(([, label]) => ({ label, state: "done" as const })),
      { label: STATUS_LABEL[t.status], state: "stopped" },
    ];
  }
  const at = TRACK.findIndex(([s]) => s === t.status);
  return TRACK.map(([, label], i) => ({
    label,
    state: i < at || (i === at && t.status === "received") ? "done" : i === at ? "current" : "todo",
  }));
}

/** Who drafted, edited or submitted it: they never decide it (four eyes). */
export function isMaker(t: Transfer, userId: string): boolean {
  return t.created_by === userId || t.submitted_by === userId || t.updated_by === userId;
}

export interface TransferActions {
  edit: boolean;
  submit: boolean;
  /** Withdraw a draft or a submitted request (the branch). */
  withdraw: boolean;
  /** Approve or reject; `decideBlocked` says why a permitted person still can't. */
  decide: boolean;
  decideBlocked: string | null;
  /** Cancel an approved transfer before dispatch (the main warehouse). */
  cancelApproved: boolean;
  dispatch: boolean;
  receive: boolean;
  resolve: boolean;
}

/** What `me` may do next on `t`, by the permissions the API checks at each site. */
export function transferActions(t: Transfer, me: Me): TransferActions {
  const at = (site: string, p: string) => canAt(me, site, p);
  const request = at(t.to_branch.id, "transfers.request");
  const approve = at(t.from_branch.id, "transfers.approve");
  const open = t.status === "draft" || t.status === "submitted";
  const deciding = t.status === "submitted" && approve;
  return {
    edit: t.status === "draft" && request,
    submit: t.status === "draft" && request,
    withdraw: open && request,
    decide: deciding,
    decideBlocked:
      deciding && isMaker(t, me.user_id)
        ? "You drafted or submitted this transfer, so someone else approves it."
        : null,
    cancelApproved: t.status === "approved" && approve,
    dispatch: t.status === "approved" && at(t.from_branch.id, "transfers.dispatch"),
    receive: t.status === "dispatched" && at(t.to_branch.id, "transfers.receive"),
    resolve: t.status === "received" && t.open_short > 0 && approve,
  };
}

/** Base units in one of the line's unit. */
export function perUnit(line: Pick<TransferLine, "quantity" | "base_quantity">): number {
  return line.quantity > 0 ? Math.max(1, Math.round(line.base_quantity / line.quantity)) : 1;
}

export interface PlannedPick {
  line_no: number;
  batch_id: string;
  location_id: string;
  lot_number: string;
  location_code: string;
  expires_on: string;
  expiry_precision: string;
  /** Whole units of the line held in this batch and location. */
  available: number;
  quantity: number;
}

/**
 * Every batch a line can be picked from, soonest expiry first (the API's FEFO
 * order), filled with the quantity asked for until it is covered. Only whole
 * units move.
 */
export function suggestPicks(line: TransferLine, stock: TransferStock[]): PlannedPick[] {
  const per = perUnit(line);
  let left = line.quantity;
  return stock
    .filter((s) => s.sku_id === line.sku_id)
    .map((s) => {
      const available = Math.floor(s.base_quantity / per);
      const quantity = Math.max(0, Math.min(available, left));
      left -= quantity;
      return {
        line_no: line.line_no,
        batch_id: s.batch_id,
        location_id: s.location_id,
        lot_number: s.lot_number,
        location_code: s.location_code,
        expires_on: s.expires_on,
        expiry_precision: s.expiry_precision,
        available,
        quantity,
      };
    })
    .filter((p) => p.available > 0);
}

/** A problem with the picks before they are sent, or null. */
export function pickProblem(lines: TransferLine[], picks: PlannedPick[]): string | null {
  if (!picks.some((p) => p.quantity > 0)) return "Pick at least one batch.";
  for (const p of picks) {
    if (!Number.isInteger(p.quantity) || p.quantity < 0)
      return `Batch ${p.lot_number}: enter whole units.`;
    if (p.quantity > p.available)
      return `Batch ${p.lot_number}: only ${p.available} available at ${p.location_code}.`;
  }
  for (const l of lines) {
    const picked = picks.filter((p) => p.line_no === l.line_no).reduce((a, p) => a + p.quantity, 0);
    if (picked > l.quantity)
      return `${l.sku_label}: ${picked} picked, more than the ${l.quantity} asked for.`;
  }
  return null;
}

export interface Arrival {
  line_no: number;
  pick_no: number;
  sent: number;
  received: number;
  damaged: number;
}

/** What did not arrive: sent less received less damaged (never negative). */
export function shortOf(a: Pick<Arrival, "sent" | "received" | "damaged">): number {
  return Math.max(0, a.sent - a.received - a.damaged);
}

/** A problem with the receipt before it is sent, or null. */
export function receiptProblem(arrivals: Arrival[]): string | null {
  for (const a of arrivals) {
    if (![a.received, a.damaged].every((n) => Number.isInteger(n) && n >= 0))
      return "Enter whole numbers, 0 or more.";
    if (a.received + a.damaged > a.sent)
      return `Line ${a.line_no}: ${a.received + a.damaged} counted, but only ${a.sent} were sent.`;
  }
  if (arrivals.every((a) => a.received + a.damaged === 0))
    return "Nothing arrived? Record at least one unit, received or damaged.";
  return null;
}

/** Errors the screens put in their own words. */
export const TRANSFER_ERROR: Record<string, string> = {
  NO_COST: "A line has no cost yet, so it can't be priced. Finance records the cost first.",
  INSUFFICIENT_STOCK: "There isn't enough stock in the batch you picked. Reload and pick again.",
  PRICING_SETTINGS_NOT_APPROVED:
    "Pricing settings aren't approved, so transfer prices can't be fixed yet.",
  SELF_APPROVAL: "You drafted or submitted this transfer, so someone else approves it.",
  INVALID_STATE: "This transfer has moved on since you opened it. Reload to see where it is.",
};

/** The internal transfer charge: value at transfer price less value at main cost. */
export function internalCharge(
  t: Pick<Transfer, "total_value" | "total_cost_value">,
): string | null {
  const v = parseDec(t.total_value ?? null);
  const c = parseDec(t.total_cost_value ?? null);
  return v && c ? toFixed(sub(v, c), 2) : null;
}

/** The main warehouse's cost of one of the line's unit, 6 places. */
export function mainUnitCost(line: TransferLine): string | null {
  return unitCost(line.average_cost ?? null, perUnit(line));
}

/**
 * The transfer markup as a percent: the setting in force before dispatch, else
 * worked out from what dispatch fixed (transfer cost over average, less one).
 */
export function markupOf(t: Transfer): string | null {
  if (t.transfer_markup) return t.transfer_markup;
  const l = t.lines.find((x) => x.average_cost && x.transfer_unit_cost);
  const avg = parseDec(l?.average_cost ?? null);
  const tc = parseDec(l?.transfer_unit_cost ?? null);
  if (!avg || !tc) return null;
  const ratio = div(sub(tc, avg), avg, 4);
  if (!ratio) return null;
  const pct = toFixed(mul(ratio, parseDec("100")!), 2);
  return pct.includes(".") ? pct.replace(/0+$/, "").replace(/\.$/, "") : pct;
}

const READ = [
  "transfers.request",
  "transfers.approve",
  "transfers.dispatch",
  "transfers.receive",
  "inventory.stock.read",
];

/** Sites whose transfers `me` reads. */
export function transferSites(me: Me) {
  const seen = new Map<string, ReturnType<typeof branchesWith>[number]>();
  for (const p of READ) for (const b of branchesWith(me, p)) seen.set(b.id, b);
  return [...seen.values()];
}
