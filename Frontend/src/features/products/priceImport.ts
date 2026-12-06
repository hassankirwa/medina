//! Price list import (design B2, BD-45): how a checked row reads, and the error report.

import type { PriceImportCheck, PriceImportRow } from "./pricingApi";
import { needsOverride } from "./pricingMath";

/** A checked row as the screen counts it: Ok rows split by the branch minimum and margin flag. */
export type Kind = "ready" | "flagged" | "below" | "no_change" | "error";

export function kindOf(r: PriceImportRow): Kind {
  if (r.result === "error") return "error";
  if (r.result === "no_change") return "no_change";
  // No cost to check against also needs the override, as at approval.
  if (r.figures && needsOverride(r.figures)) return "below";
  if (r.figures?.margin_flagged) return "flagged";
  return "ready";
}

/** The rows left out, with why, as a CSV to fix the file by. */
export function errorReport(result: PriceImportCheck): string {
  const cell = (v: string | number) => {
    const s = String(v);
    return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
  };
  const lines = [["row", "product_code", "price_level", "new_price", "result", "notes"]];
  for (const r of result.rows)
    if (r.result !== "ok")
      lines.push([
        String(r.row),
        r.product_code,
        r.price_level,
        r.new_price_text,
        r.result === "error" ? "error" : "no change",
        r.notes.join("; "),
      ]);
  return lines.map((l) => l.map(cell).join(",")).join("\r\n") + "\r\n";
}
