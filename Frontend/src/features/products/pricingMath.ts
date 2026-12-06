//! Exact decimal arithmetic for prices, costs and percentages (BD-04, BD-07).
//! Money arrives and leaves as decimal strings; everything here works on
//! scaled bigints, never JS floats (FRONTEND_PLAN §6 rule 7). The rules mirror
//! the backend's `medina_domain::pricing` so a preview matches what the API
//! will store: prices rounded half up by the setting, percentages half away
//! from zero to 2 places, minimum prices up to the next cent.

/** A decimal as `v / 10^s`. */
export interface Dec {
  v: bigint;
  s: number;
}

const DECIMAL = /^-?\d+(\.\d+)?$/;
const pow10 = (n: number) => 10n ** BigInt(n);

export function parseDec(raw: string | null | undefined): Dec | null {
  if (raw == null) return null;
  const t = raw.trim();
  if (!DECIMAL.test(t)) return null;
  const neg = t.startsWith("-");
  const [int, frac = ""] = (neg ? t.slice(1) : t).split(".");
  const v = BigInt(`${int}${frac}`);
  return { v: neg ? -v : v, s: frac.length };
}

function rescaleUp(d: Dec, s: number): bigint {
  return d.v * pow10(s - d.s);
}

function align(a: Dec, b: Dec): [bigint, bigint, number] {
  const s = Math.max(a.s, b.s);
  return [rescaleUp(a, s), rescaleUp(b, s), s];
}

export function cmp(a: Dec, b: Dec): number {
  const [x, y] = align(a, b);
  return x < y ? -1 : x > y ? 1 : 0;
}

export function sub(a: Dec, b: Dec): Dec {
  const [x, y, s] = align(a, b);
  return { v: x - y, s };
}

export function mul(a: Dec, b: Dec): Dec {
  return { v: a.v * b.v, s: a.s + b.s };
}

/** `n / d` (bigints) rounded to an integer: half away from zero, or up (towards +∞). */
function divInt(n: bigint, d: bigint, mode: "half" | "ceil"): bigint {
  if (d < 0n) return divInt(-n, -d, mode);
  const q = n / d;
  const r = n % d;
  if (r === 0n) return q;
  if (mode === "ceil") return n > 0n ? q + 1n : q;
  const twice = (r < 0n ? -r : r) * 2n;
  if (twice >= d) return n > 0n ? q + 1n : q - 1n;
  return q;
}

/** Round to `places`: half away from zero (the backend's money and percent rule) or up. */
export function round(d: Dec, places: number, mode: "half" | "ceil" = "half"): Dec {
  if (d.s <= places) return { v: rescaleUp(d, places), s: places };
  return { v: divInt(d.v, pow10(d.s - places), mode), s: places };
}

/** `a / b` to `places`, half away from zero; null when `b` is zero. */
export function div(a: Dec, b: Dec, places: number): Dec | null {
  if (b.v === 0n) return null;
  // a.v/10^a.s ÷ b.v/10^b.s = a.v·10^b.s / (b.v·10^a.s); scaled by 10^places.
  const n = a.v * pow10(b.s + places);
  const d = b.v * pow10(a.s);
  return { v: divInt(n, d, "half"), s: places };
}

export function toFixed(d: Dec, places: number): string {
  const r = round(d, places);
  const neg = r.v < 0n;
  const digits = (neg ? -r.v : r.v).toString().padStart(places + 1, "0");
  const int = digits.slice(0, digits.length - places);
  const frac = places ? `.${digits.slice(digits.length - places)}` : "";
  return `${neg ? "-" : ""}${int}${frac}`;
}

const HUNDRED: Dec = { v: 100n, s: 0 };
const ONE: Dec = { v: 1n, s: 0 };

function group(int: string): string {
  return int.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

/** "1,234.50" from "1234.5" or "1234.500000"; a dash without a value. */
export function formatMoney(raw: string | null | undefined, places = 2): string {
  const d = parseDec(raw ?? null);
  if (!d) return raw ? raw : "—";
  const s = toFixed(d, places);
  const neg = s.startsWith("-");
  const [int, frac] = (neg ? s.slice(1) : s).split(".");
  return `${neg ? "-" : ""}${group(int ?? "0")}${frac ? `.${frac}` : ""}`;
}

/** "22.5%" from "22.50"; signed ("+5.0%") for a change. */
export function formatPercent(
  raw: string | null | undefined,
  opts: { signed?: boolean; places?: number } = {},
): string {
  const d = parseDec(raw ?? null);
  if (!d) return "—";
  const s = toFixed(d, opts.places ?? 1);
  const sign = opts.signed && d.v > 0n ? "+" : "";
  return `${sign}${s}%`;
}

export type Rounding = "half_up_whole_shilling" | "half_up_cent";
export type MarkupBasis = "markup" | "margin";

/** A typed price: KES above zero with at most 2 places. */
export function priceError(raw: string): string | null {
  const t = raw.trim();
  if (!/^\d+(\.\d{1,2})?$/.test(t)) {
    return /^\d+\.\d{3,}$/.test(t)
      ? "At most 2 decimal places (cents)."
      : 'A price in KES above zero, such as "336.00".';
  }
  const d = parseDec(t);
  if (!d || d.v <= 0n) return "A price above zero.";
  return null;
}

/** The price that takes effect: half up to whole shillings or cents (BD-04), 2 places. */
export function roundPrice(raw: string, rounding: Rounding): string | null {
  const d = parseDec(raw);
  if (!d) return null;
  const whole = round(d, rounding === "half_up_whole_shilling" ? 0 : 2);
  return toFixed(whole, 2);
}

/** A fraction × 100, half away from zero to 2 places. */
function percent(fraction: Dec | null): string | null {
  return fraction ? toFixed(round(mul(fraction, HUNDRED), 2), 2) : null;
}

/** `(new − old) ÷ old`, percent; null without an old price. */
export function changePercent(next: string, old: string | null | undefined): string | null {
  const n = parseDec(next);
  const o = parseDec(old ?? null);
  if (!n || !o || o.v === 0n) return null;
  return percent(div(sub(n, o), o, 12));
}

/** Gross margin `(price − cost) ÷ price`, percent. */
export function marginPercent(price: string, cost: string | null | undefined): string | null {
  const p = parseDec(price);
  const c = parseDec(cost ?? null);
  if (!p || !c || p.v === 0n) return null;
  return percent(div(sub(p, c), p, 12));
}

/** Markup `(price − cost) ÷ cost`, percent. */
export function markupPercent(price: string, cost: string | null | undefined): string | null {
  const p = parseDec(price);
  const c = parseDec(cost ?? null);
  if (!p || !c || c.v === 0n) return null;
  return percent(div(sub(p, c), c, 12));
}

/**
 * The least price meeting `minimum` percent on `unitCost`, up to the cent: cost × (1 + m)
 * on the markup basis, cost ÷ (1 − m) on the margin basis. Null when none can (m ≥ 100%
 * on margin).
 */
export function minimumPrice(
  unitCost: string | null | undefined,
  minimum: string,
  basis: MarkupBasis,
): string | null {
  const value = raise(unitCost, minimum, basis);
  return value ? toFixed(round(value, 2, "ceil"), 2) : null;
}

/** `cost` raised by `percent` on the basis: cost × (1 + m), or cost ÷ (1 − m). Exact. */
function raise(cost: string | null | undefined, percent: string, basis: MarkupBasis): Dec | null {
  const c = parseDec(cost ?? null);
  const m = parseDec(percent);
  if (!c || !m) return null;
  const fraction = div(m, HUNDRED, 12)!;
  if (basis === "markup")
    return mul(c, { v: rescaleUp(ONE, fraction.s) + fraction.v, s: fraction.s });
  const rest = sub(ONE, fraction);
  if (rest.v <= 0n) return null;
  return div(c, rest, 12);
}

/**
 * What a branch pays the main warehouse for a unit costing `unitCost` (BD-20, BD-23): the
 * transfer price, cost raised by the transfer markup, half away from zero to 6 places.
 * KES 248.00 at 2%: 252.960000.
 */
export function transferCost(
  unitCost: string | null | undefined,
  settings: Pick<PricingValues, "markup_basis" | "min_markup_main_to_branch">,
): string | null {
  const value = raise(unitCost, settings.min_markup_main_to_branch, settings.markup_basis);
  return value ? toFixed(round(value, 6), 6) : null;
}

/** `average × base units`, half away from zero to 6 places (the cost of one unit). */
export function unitCost(average: string | null | undefined, baseQuantity: number): string | null {
  const a = parseDec(average ?? null);
  if (!a) return null;
  return toFixed(round(mul(a, { v: BigInt(baseQuantity), s: 0 }), 6), 6);
}

export function lessThan(a: string, b: string): boolean {
  const x = parseDec(a);
  const y = parseDec(b);
  return !!x && !!y && cmp(x, y) < 0;
}

export function isZero(raw: string | null | undefined): boolean {
  const d = parseDec(raw ?? null);
  return !!d && d.v === 0n;
}

/** A percentage setting: 0 up to `max`, at most 2 places. */
export function percentError(raw: string, max: string, maxInclusive = true): string | null {
  const t = raw.trim();
  if (!/^\d+(\.\d{1,2})?$/.test(t)) return "A percentage such as 10 or 12.5, at most 2 places.";
  const d = parseDec(t)!;
  const m = parseDec(max)!;
  const c = cmp(d, m);
  if (c > 0 || (!maxInclusive && c === 0))
    return maxInclusive ? `At most ${max}%.` : `Below ${max}%.`;
  return null;
}

export interface PriceFigures {
  unit_cost: string | null;
  branch_cost: string | null;
  markup_percent: string | null;
  margin_percent: string | null;
  minimum_price: string | null;
  below_minimum: boolean | null;
  margin_flagged: boolean | null;
}

export interface PricingValues {
  markup_basis: MarkupBasis;
  min_markup_main_to_branch: string;
  min_markup_branch_selling: string;
  margin_flag_below: string;
  rounding: Rounding;
}

/**
 * Who sells at a price (BD-44): the organization list (sold at the main warehouse, earning
 * on the company's cost, inherited by branches) or a branch (earning on its branch cost).
 */
export type Seller = "organization" | "branch";

/**
 * A price against the costs of its unit, as the API's `check`. The minimum is always the
 * branch's: branch cost (cost + transfer markup) + the branch-selling markup, because a
 * branch sells an organization price it inherits. Markup and margin are on the seller's
 * cost. Without a cost or settings the checks are null.
 */
export function checkPrice(
  price: string,
  averageCost: string | null | undefined,
  baseQuantity: number,
  settings: PricingValues | null | undefined,
  seller: Seller = "organization",
): PriceFigures {
  const company = isZero(averageCost) ? null : unitCost(averageCost, baseQuantity);
  const branch = company && settings ? transferCost(company, settings) : null;
  const cost = seller === "branch" ? branch : company;
  const margin = cost ? marginPercent(price, cost) : null;
  const minimum =
    branch && settings
      ? minimumPrice(branch, settings.min_markup_branch_selling, settings.markup_basis)
      : null;
  return {
    unit_cost: cost,
    branch_cost: branch,
    markup_percent: cost ? markupPercent(price, cost) : null,
    margin_percent: margin,
    minimum_price: minimum,
    below_minimum: branch && settings ? minimum == null || lessThan(price, minimum) : null,
    margin_flagged: margin && settings ? lessThan(margin, settings.margin_flag_below) : null,
  };
}

/** Approving needs an override: under the minimum, or no cost to check against. */
export function needsOverride(f: { below_minimum?: boolean | null }): boolean {
  return f.below_minimum !== false;
}
