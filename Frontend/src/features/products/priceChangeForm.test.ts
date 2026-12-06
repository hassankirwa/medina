import { describe, expect, it } from "vitest";
import { apiErrors, previewRow, priceRows, toLines, validate } from "./priceChangeForm";
import type { SkuPrices } from "./pricingApi";

const SETTINGS = {
  markup_basis: "markup" as const,
  min_markup_main_to_branch: "2",
  min_markup_branch_selling: "10",
  margin_flag_below: "15",
  rounding: "half_up_whole_shilling" as const,
};

const price = (level: "wholesale" | "retail", unit: string, p: string, base: number) => ({
  id: `${level}-${unit}`,
  source: "organization" as const,
  level,
  unit_code: unit,
  base_quantity: base,
  price: p,
  effective_from: "2026-07-01",
  price_change_id: "c1",
  price_change_number: 1,
  approved_at: "2026-07-01T00:00:00Z",
  approved_by: "u",
  approved_by_name: "Someone",
});

const PRICES: SkuPrices = {
  as_of: "2026-12-06",
  sku_id: "s",
  sku_label: "Paracetamol, box of 100",
  stock_code: "SKU-000101",
  product_id: "p",
  product_label: "Paracetamol",
  seller: "organization",
  units: [
    { unit_code: "strip", unit_name: "strip", base_quantity: 10 },
    { unit_code: "box", unit_name: "box", base_quantity: 100 },
  ],
  in_force: [price("wholesale", "box", "320.00", 100), price("retail", "strip", "40.00", 10)],
  scheduled: [],
};

describe("price change form", () => {
  const rows = priceRows(PRICES);

  it("has a row per level and sale unit, largest unit first, with today's price", () => {
    expect(rows.map((r) => [r.key, r.current])).toEqual([
      ["wholesale:box", "320.00"],
      ["wholesale:strip", null],
      ["retail:box", null],
      ["retail:strip", "40.00"],
    ]);
  });

  it("requires a price, a reason and a date today or later", () => {
    const form = {
      prices: { "wholesale:box": "1.001" },
      reason: " ",
      effective_from: "2026-12-01",
    };
    expect(validate(form, rows, "2026-12-06")).toEqual({
      "wholesale:box": "At most 2 decimal places (cents).",
      reason: "Say why the price changes.",
      effective_from: "Today or later.",
    });
    expect(
      validate({ prices: {}, reason: "x", effective_from: "2026-12-06" }, rows, "2026-12-06"),
    ).toEqual({ lines: "Enter at least one new price." });
  });

  it("refuses a price that is already in force from today, not from a later date", () => {
    const form = {
      prices: { "wholesale:box": "320", "retail:strip": "42" },
      reason: "Cost up",
      effective_from: "2026-12-06",
    };
    expect(validate(form, rows, "2026-12-06")).toEqual({
      "wholesale:box": "Same as the price now. Leave it blank.",
    });
    expect(validate({ ...form, effective_from: "2027-01-01" }, rows, "2026-12-06")).toEqual({});
  });

  it("sends only typed prices and maps the API's line errors back to rows", () => {
    const form = {
      prices: { "retail:strip": " 42 ", "wholesale:box": "336" },
      reason: "Cost up",
      effective_from: "2027-01-01",
    };
    const { lines, keys } = toLines(form, rows);
    expect(lines).toEqual([
      { level: "wholesale", unit_code: "box", price: "336" },
      { level: "retail", unit_code: "strip", price: "42" },
    ]);
    expect(
      apiErrors(
        [
          { field: "lines[1].price", message: "too low" },
          { field: "reason", message: "too long" },
        ],
        keys,
      ),
    ).toEqual({ "retail:strip": "too low", reason: "too long" });
  });

  it("previews rounding, change and margins against the average cost", () => {
    const p = previewRow(rows[0]!, "335.5", SETTINGS, "2.480000");
    expect(p).toMatchObject({ rounded: "336.00", change: "5.00", marginNow: "22.50" });
    expect(p.figures).toMatchObject({ margin_percent: "26.19", below_minimum: false });
    expect(previewRow(rows[0]!, "abc", SETTINGS, "2.48").rounded).toBeNull();
  });
});
