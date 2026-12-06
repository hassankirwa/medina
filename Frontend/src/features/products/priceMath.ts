//! Exact decimal arithmetic for prices and costs (rule 7: never JS floats for
//! money). Values arrive as decimal strings; here they become bigint millionths
//! (the API's cost scale is 6 places), are worked on exactly, and are rounded
//! half up (away from zero) only when shown.

const SCALE = 6;
const ONE = 10n ** BigInt(SCALE);
const DECIMAL = /^(-)?(\d+)(?:\.(\d+))?$/;

/** a ÷ b rounded half away from zero. */
function divRound(a: bigint, b: bigint): bigint {
  const q = a / b;
  const r = a % b;
  const abs = (x: bigint) => (x < 0n ? -x : x);
  if (2n * abs(r) >= abs(b)) return q + (a < 0n !== b < 0n ? -1n : 1n);
  return q;
}

/** A decimal string as millionths; null when it isn't a plain decimal. */
export function toMicro(v: string | null | undefined): bigint | null {
  const m = v == null ? null : DECIMAL.exec(v.trim());
  if (!m) return null;
  const frac = m[3] ?? "";
  let n: bigint;
  if (frac.length <= SCALE) {
    n = BigInt(m[2]! + frac.padEnd(SCALE, "0"));
  } else {
    const extra = 10n ** BigInt(frac.length - SCALE);
    n = divRound(BigInt(m[2]! + frac), extra);
  }
  return m[1] ? -n : n;
}

/** Millionths as a decimal string with `places` places (0-6), rounded half up. */
export function fromMicro(n: bigint, places: number): string {
  const unit = 10n ** BigInt(SCALE - places);
  const r = divRound(n, unit);
  const neg = r < 0n;
  const digits = (neg ? -r : r).toString().padStart(places + 1, "0");
  const int = digits.slice(0, digits.length - places);
  const frac = places > 0 ? `.${digits.slice(digits.length - places)}` : "";
  return `${neg ? "-" : ""}${int}${frac}`;
}

/** A decimal string rounded half up to `places`; null in, null out. */
export function roundDecimal(v: string | null | undefined, places: number): string | null {
  const n = toMicro(v);
  return n == null ? null : fromMicro(n, places);
}

/** -1, 0 or 1; null when either side isn't a decimal. */
export function compareDecimal(a: string | null | undefined, b: string | null | undefined) {
  const x = toMicro(a);
  const y = toMicro(b);
  if (x == null || y == null) return null;
  return x < y ? -1 : x > y ? 1 : 0;
}

/** `v × n` for a whole number of units, kept at 6 places. */
export function timesQuantity(v: string | null | undefined, n: number): string | null {
  const x = toMicro(v);
  if (x == null || !Number.isSafeInteger(n)) return null;
  return fromMicro(x * BigInt(n), SCALE);
}

/** Sum of decimal strings, 6 places; null when any isn't a decimal. */
export function sumDecimals(values: Array<string | null | undefined>): string | null {
  let total = 0n;
  for (const v of values) {
    const x = toMicro(v);
    if (x == null) return null;
    total += x;
  }
  return fromMicro(total, SCALE);
}

/** `(a − b) ÷ d × 100`, 2 places: margin with d = price, markup with d = cost. */
export function percentOf(
  a: string | null | undefined,
  b: string | null | undefined,
  d: string | null | undefined,
): string | null {
  const x = toMicro(a);
  const y = toMicro(b);
  const z = toMicro(d);
  if (x == null || y == null || z == null || z === 0n) return null;
  return fromMicro(divRound((x - y) * 100n * ONE, z), 2);
}

/** Gross margin `(price − cost) ÷ price`, percent, 2 places. */
export function marginPercent(price: string | null | undefined, cost: string | null | undefined) {
  return percentOf(price, cost, price);
}

/** Markup `(price − cost) ÷ cost`, percent, 2 places. */
export function markupPercent(price: string | null | undefined, cost: string | null | undefined) {
  return percentOf(price, cost, cost);
}

/** Whether a margin is under the flag threshold (both percent strings). */
export function marginFlagged(
  margin: string | null | undefined,
  threshold: string | null | undefined,
): boolean {
  return compareDecimal(margin, threshold) === -1;
}

function group(int: string): string {
  return int.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

/** "KES 1,234.56" from a decimal string, rounded half up to cents; "—" without one. */
export function formatKes(v: string | null | undefined): string {
  const r = roundDecimal(v, 2);
  if (r == null) return v == null || v === "" ? "—" : v;
  const neg = r.startsWith("-");
  const [int, frac] = (neg ? r.slice(1) : r).split(".");
  return `${neg ? "− " : ""}KES ${group(int!)}.${frac}`;
}

/** A large value for a summary card: "KES 18.4M", "KES 950.2K"; exact below 100,000. */
export function formatKesCompact(v: string | null | undefined): string {
  const n = toMicro(v);
  if (n == null) return formatKes(v);
  const abs = n < 0n ? -n : n;
  const step = (power: bigint, suffix: string) => {
    // Tenths of the unit, rounded half up: 18,437,250 → 184 tenths of a million.
    const tenths = divRound(abs * 10n, 10n ** power * ONE);
    const decimal = tenths % 10n === 0n ? "" : `.${tenths % 10n}`;
    return `${n < 0n ? "− " : ""}KES ${group((tenths / 10n).toString())}${decimal}${suffix}`;
  };
  if (abs >= 1_000_000_000n * ONE) return step(9n, "B");
  if (abs >= 1_000_000n * ONE) return step(6n, "M");
  if (abs >= 100_000n * ONE) return step(3n, "K");
  return formatKes(v);
}

/** "22.5%" from "22.50": trailing zeros dropped; "—" without a value. */
export function formatPercent(v: string | null | undefined): string {
  const r = roundDecimal(v, 2);
  if (r == null) return "—";
  const trimmed = r.includes(".") ? r.replace(/0+$/, "").replace(/\.$/, "") : r;
  return `${trimmed.replace(/^-/, "−")}%`;
}
