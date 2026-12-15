//! Brand colour arithmetic for branded documents (plan purchase-order-documents E.3), the same
//! rules the PDFs use (`pdf_layout.rs`): WCAG 2 relative luminance and contrast, text on the
//! brand colour in white or the app's ink (whichever contrasts more), the title in the brand
//! colour when it reads as large text on white (3:1), and row stripes 9% of the colour on white.

export const DEFAULT_BRAND_COLOR = "#0b4fd1";
/** The app's ink: near-black text for a light brand colour. */
export const INK = "#0f1b3d";
const WHITE = "#ffffff";

type Rgb = [number, number, number];

/** `#rrggbb` (either case) as bytes; `null` for anything else. */
export function parseHex(hex: string): Rgb | null {
  const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex.trim());
  if (!m) return null;
  const [, r = "", g = "", b = ""] = m;
  return [parseInt(r, 16), parseInt(g, 16), parseInt(b, 16)];
}

export function isHex(hex: string): boolean {
  return parseHex(hex) !== null;
}

const toHex = ([r, g, b]: Rgb) =>
  `#${[r, g, b].map((c) => c.toString(16).padStart(2, "0")).join("")}`;

/** WCAG 2 relative luminance, 0 (black) to 1 (white). */
export function luminance(hex: string): number {
  const lin = (c: number) => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  const [r, g, b] = parseHex(hex) ?? [0, 0, 0];
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** WCAG 2 contrast ratio of two colours, 1 to 21. */
export function contrast(a: string, b: string): number {
  const [la, lb] = [luminance(a), luminance(b)];
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

/** Text on the brand colour: white or the app's ink, whichever contrasts more. */
export function textOn(brand: string): string {
  return contrast(brand, WHITE) >= contrast(brand, INK) ? WHITE : INK;
}

/** The colour mixed with white: `percent` of the colour, the rest white. */
export function tint(hex: string, percent: number): string {
  const [r, g, b] = parseHex(hex) ?? [255, 255, 255];
  const p = Math.min(Math.max(Math.round(percent), 0), 100);
  const mix = (c: number) => Math.floor((c * p + 255 * (100 - p) + 50) / 100);
  return toHex([mix(r), mix(g), mix(b)]);
}

/** The title on white: the brand colour when it reads as large text (3:1), else ink. */
export function titleOn(brand: string): string {
  return contrast(brand, WHITE) >= 3 ? brand : INK;
}

/** The colour at `opacity` (0–1): over white it looks like `tint`, and lets a watermark
 * underneath show through. */
export function translucent(hex: string, opacity: number): string {
  const [r, g, b] = parseHex(hex) ?? [255, 255, 255];
  return `rgba(${r}, ${g}, ${b}, ${opacity})`;
}

/** How a branded document is coloured, as CSS custom properties. */
export function brandVars(color: string | null | undefined): Record<string, string> {
  const brand = color && isHex(color) ? color.toLowerCase() : DEFAULT_BRAND_COLOR;
  return {
    "--doc-brand": brand,
    "--doc-on-brand": textOn(brand),
    "--doc-title": titleOn(brand),
    "--doc-stripe": translucent(brand, 0.09),
  };
}
