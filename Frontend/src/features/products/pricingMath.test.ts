import { describe, expect, it } from "vitest";
import {
  changePercent,
  checkPrice,
  formatMoney,
  formatPercent,
  marginPercent,
  markupPercent,
  minimumPrice,
  transferCost,
  needsOverride,
  percentError,
  priceError,
  roundPrice,
  unitCost,
} from "./pricingMath";

const SETTINGS = {
  markup_basis: "markup" as const,
  min_markup_main_to_branch: "2",
  min_markup_branch_selling: "10",
  margin_flag_below: "15",
  rounding: "half_up_whole_shilling" as const,
};

describe("pricing math (exact decimals, never floats)", () => {
  it("formats money and percentages from decimal strings", () => {
    expect(formatMoney("1234.5")).toBe("1,234.50");
    expect(formatMoney("248.000000")).toBe("248.00");
    expect(formatMoney("0.005")).toBe("0.01");
    expect(formatMoney("1234567.891")).toBe("1,234,567.89");
    expect(formatMoney(null)).toBe("—");
    expect(formatPercent("22.50")).toBe("22.5%");
    expect(formatPercent("5.04", { signed: true })).toBe("+5.0%");
    expect(formatPercent("-3.25", { signed: true })).toBe("-3.3%");
    expect(formatPercent(undefined)).toBe("—");
  });

  it("rounds a typed price by the setting, half up", () => {
    expect(roundPrice("335.50", "half_up_whole_shilling")).toBe("336.00");
    expect(roundPrice("335.49", "half_up_whole_shilling")).toBe("335.00");
    expect(roundPrice("335.4", "half_up_cent")).toBe("335.40");
    expect(roundPrice("0.40", "half_up_whole_shilling")).toBe("0.00");
  });

  it("checks typed prices", () => {
    expect(priceError("336")).toBeNull();
    expect(priceError("336.00")).toBeNull();
    expect(priceError("1.001")).toMatch(/2 decimal places/);
    expect(priceError("abc")).toMatch(/price in KES/);
    expect(priceError("0")).toMatch(/above zero/);
    expect(priceError("-5")).toMatch(/price in KES/);
  });

  it("computes change, margin and markup like the API (half away from zero, 2 places)", () => {
    expect(changePercent("336.00", "320.00")).toBe("5.00");
    expect(changePercent("399.00", "380.00")).toBe("5.00");
    expect(changePercent("300", "320")).toBe("-6.25");
    expect(changePercent("336", null)).toBeNull();
    // 0.1 + 0.2 style traps: exact arithmetic gives the exact answer.
    expect(marginPercent("0.30", "0.10")).toBe("66.67");
    expect(marginPercent("320.00", "248.000000")).toBe("22.50");
    expect(markupPercent("320.00", "248.000000")).toBe("29.03");
  });

  it("finds the minimum price on either basis, up to the cent", () => {
    expect(minimumPrice("248.000000", "10", "markup")).toBe("272.80");
    expect(minimumPrice("10.001", "0", "markup")).toBe("10.01");
    expect(minimumPrice("248", "10", "margin")).toBe("275.56");
    expect(minimumPrice("248", "100", "margin")).toBeNull();
  });

  it("checks a price against the cost of its unit", () => {
    expect(unitCost("2.480000", 100)).toBe("248.000000");
    // An organization price earns on the company's cost but meets the branch minimum:
    // 248.00 + 2% transfer = 252.96, + 10% = 278.256 → 278.26 (BD-44).
    const ok = checkPrice("320.00", "2.480000", 100, SETTINGS);
    expect(ok).toMatchObject({
      unit_cost: "248.000000",
      branch_cost: "252.960000",
      margin_percent: "22.50",
      minimum_price: "278.26",
      below_minimum: false,
      margin_flagged: false,
    });
    expect(checkPrice("275.00", "2.480000", 100, SETTINGS).below_minimum).toBe(true);
    expect(needsOverride(ok)).toBe(false);
    const low = checkPrice("260.00", "2.480000", 100, SETTINGS);
    expect(low.below_minimum).toBe(true);
    expect(low.margin_flagged).toBe(true);
    expect(needsOverride(low)).toBe(true);
    const noCost = checkPrice("260.00", null, 100, SETTINGS);
    expect(noCost.below_minimum).toBeNull();
    expect(needsOverride(noCost)).toBe(true);
  });

  it("checks a branch price on the branch cost (the transfer price)", () => {
    expect(transferCost("100", SETTINGS)).toBe("102.000000");
    // Mombasa's 290.00 on its 252.96 cost: 12.77% margin, flagged, above the minimum.
    expect(checkPrice("290.00", "2.480000", 100, SETTINGS, "branch")).toMatchObject({
      unit_cost: "252.960000",
      branch_cost: "252.960000",
      margin_percent: "12.77",
      minimum_price: "278.26",
      below_minimum: false,
      margin_flagged: true,
    });
    // A strip of 10: cost 25.296, minimum 27.83; 27.50 needs the override.
    const strip = checkPrice("27.50", "2.480000", 10, SETTINGS, "branch");
    expect(strip.minimum_price).toBe("27.83");
    expect(needsOverride(strip)).toBe(true);
  });

  it("checks percentage settings", () => {
    expect(percentError("10", "1000")).toBeNull();
    expect(percentError("12.5", "1000")).toBeNull();
    expect(percentError("1000.01", "1000")).toMatch(/At most/);
    expect(percentError("100", "100", false)).toMatch(/Below 100/);
    expect(percentError("1.234", "100")).toMatch(/2 places/);
  });
});
