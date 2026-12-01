//! Quantity arithmetic shared by the receiving and quarantine screens.

import type { Order, Receipt, ReceiptLine } from "./api";

/** Base units in one unit of the line (a box of 100 → 100). */
export function lineFactor(l: ReceiptLine): number {
  const units = l.quantity + l.bonus_quantity;
  return units > 0 ? l.received_base_quantity / units : 1;
}

/** What is waiting, in the line's unit when it divides evenly. */
export function waitingIn(l: ReceiptLine): { quantity: number; unit: string } | null {
  const f = lineFactor(l);
  return Number.isInteger(f) && f > 0 && l.undecided_base_quantity % f === 0
    ? { quantity: l.undecided_base_quantity / f, unit: l.unit_code }
    : null;
}

/** Base units a receipt brings in, worked out from the order's pack sizes: the API
 *  fills `received_base_quantity` in only when the receipt is posted. */
export function baseUnits(order: Order, receipt: Receipt): number {
  return receipt.lines.reduce((n, l) => {
    const ol = order.lines.find((x) => x.line_no === l.order_line_no);
    return ol ? n + ((l.quantity + l.bonus_quantity) * ol.numerator) / ol.denominator : n;
  }, 0);
}

/** Base units still in quarantine without a decision. */
export function awaiting(r: Receipt): number {
  return r.status === "posted" ? r.lines.reduce((n, l) => n + l.undecided_base_quantity, 0) : 0;
}

export function unitFactor(u: { numerator: number; denominator: number }): string {
  return u.denominator === 1 ? `${u.numerator} base` : `${u.numerator}/${u.denominator} base`;
}
