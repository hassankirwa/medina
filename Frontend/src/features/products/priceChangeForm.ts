//! The price change form (PriceChange design, screen 5) as plain data: one row
//! per price level and sale unit, prices typed as strings, a reason and an
//! effective date. Previews use the same exact rules as the API (pricingMath).

import type { FieldError } from "../../api/client";
import type {
  PriceChange,
  PriceLevel,
  PriceLineRequest,
  PriceSource,
  PricingValues,
  SkuPrices,
} from "./pricingApi";
import { LEVELS } from "./pricingLabels";
import {
  changePercent,
  checkPrice,
  cmp,
  parseDec,
  marginPercent,
  priceError,
  roundPrice,
  type PriceFigures,
  type Seller,
} from "./pricingMath";

export interface PriceRow {
  key: string;
  level: PriceLevel;
  unit_code: string;
  unit_name: string;
  base_quantity: number;
  /** In force today; null when the level and unit have no price yet. */
  current: string | null;
  /** Where today's price comes from: the branch's own list or the organization's. */
  source?: PriceSource | null;
}

export const rowKey = (level: string, unit: string) => `${level}:${unit}`;

/** Wholesale rows first, then retail; units largest first, as the API lists them. */
export function priceRows(prices: SkuPrices): PriceRow[] {
  const units = [...prices.units].sort((a, b) => b.base_quantity - a.base_quantity);
  const rows: PriceRow[] = [];
  for (const level of LEVELS)
    for (const u of units) {
      const current = prices.in_force.find((p) => p.level === level && p.unit_code === u.unit_code);
      rows.push({
        key: rowKey(level, u.unit_code),
        level,
        unit_code: u.unit_code,
        unit_name: u.unit_name,
        base_quantity: u.base_quantity,
        current: current?.price ?? null,
        source: current?.source ?? null,
      });
    }
  return rows;
}

export interface PriceChangeForm {
  prices: Record<string, string>;
  reason: string;
  effective_from: string;
}

export function emptyForm(effectiveFrom: string): PriceChangeForm {
  return { prices: {}, reason: "", effective_from: effectiveFrom };
}

/** A draft back into the form: the prices as typed. */
export function formFromChange(c: PriceChange): PriceChangeForm {
  const prices: Record<string, string> = {};
  for (const l of c.lines) prices[rowKey(l.level, l.unit_code)] = l.requested_price;
  return { prices, reason: c.reason, effective_from: c.effective_from };
}

export type FormErrors = Record<string, string>;

/** What must be fixed before sending; keys are row keys, `reason`, `effective_from`, `lines`. */
export function validate(form: PriceChangeForm, rows: PriceRow[], today: string): FormErrors {
  const errors: FormErrors = {};
  let any = false;
  for (const r of rows) {
    const typed = form.prices[r.key]?.trim() ?? "";
    if (!typed) continue;
    any = true;
    const e = priceError(typed);
    if (e) errors[r.key] = e;
    // From today the price in force is known here; later dates are checked by the API.
    else if (r.current && form.effective_from === today) {
      const [a, b] = [parseDec(typed), parseDec(r.current)];
      if (a && b && cmp(a, b) === 0) errors[r.key] = "Same as the price now. Leave it blank.";
    }
  }
  if (!any) errors.lines = "Enter at least one new price.";
  if (!form.reason.trim()) errors.reason = "Say why the price changes.";
  else if (form.reason.trim().length > 1000) errors.reason = "At most 1,000 characters.";
  if (!/^\d{4}-\d{2}-\d{2}$/.test(form.effective_from))
    errors.effective_from = "Choose the date the new prices start.";
  else if (form.effective_from < today) errors.effective_from = "Today or later.";
  return errors;
}

/** The typed prices, in row order; the rows they belong to, for mapping API errors back. */
export function toLines(
  form: PriceChangeForm,
  rows: PriceRow[],
): {
  lines: PriceLineRequest[];
  keys: string[];
} {
  const lines: PriceLineRequest[] = [];
  const keys: string[] = [];
  for (const r of rows) {
    const typed = form.prices[r.key]?.trim() ?? "";
    if (!typed) continue;
    lines.push({ level: r.level, unit_code: r.unit_code, price: typed });
    keys.push(r.key);
  }
  return { lines, keys };
}

/** The API's VALIDATION_FAILED fields onto the form: `lines[1].price` → that row. */
export function apiErrors(fields: FieldError[], keys: string[]): FormErrors {
  const out: FormErrors = {};
  for (const f of fields) {
    const m = /^lines\[(\d+)\]/.exec(f.field);
    const key = m ? keys[Number(m[1])] : f.field === "lines" ? "lines" : f.field;
    if (key) out[key] ??= f.message;
  }
  return out;
}

export interface RowPreview {
  /** As the setting rounds it: what would take effect. */
  rounded: string | null;
  change: string | null;
  marginNow: string | null;
  figures: PriceFigures | null;
}

/** What a typed price would become, against today's price and cost. */
export function previewRow(
  row: PriceRow,
  typed: string,
  settings: PricingValues | null | undefined,
  averageCost: string | null | undefined,
  seller: Seller = "organization",
): RowPreview {
  const t = typed.trim();
  const ok = t !== "" && priceError(t) == null;
  const rounded = ok ? (settings ? roundPrice(t, settings.rounding) : t) : null;
  const figures = rounded
    ? checkPrice(rounded, averageCost, row.base_quantity, settings, seller)
    : null;
  const nowFigures = row.current
    ? checkPrice(row.current, averageCost, row.base_quantity, settings, seller)
    : null;
  return {
    rounded,
    change: rounded ? changePercent(rounded, row.current) : null,
    marginNow: nowFigures?.unit_cost ? marginPercent(row.current!, nowFigures.unit_cost) : null,
    figures,
  };
}
