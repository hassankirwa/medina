import { describe, expect, it } from "vitest";
import {
  compareDecimal,
  formatKes,
  formatKesCompact,
  formatPercent,
  fromMicro,
  marginFlagged,
  marginPercent,
  markupPercent,
  roundDecimal,
  sumDecimals,
  timesQuantity,
  toMicro,
} from "./priceMath";
import {
  costFor,
  headlineWholesale,
  isFlagged,
  priceChangeNumber,
  priceChangePath,
  receiptRef,
  referenceUnit,
  sortPrices,
  type SkuPrice,
  type SkuPrices,
} from "./pricingReads";

describe("exact decimals", () => {
  it("parses and rounds half up, away from zero, without floats", () => {
    expect(toMicro("41.666667")).toBe(41_666_667n);
    expect(toMicro("0.1")).toBe(100_000n);
    expect(toMicro("-2.5")).toBe(-2_500_000n);
    expect(toMicro("1.0000005")).toBe(1_000_001n);
    expect(toMicro("1e3")).toBeNull();
    expect(toMicro("")).toBeNull();
    expect(fromMicro(2_005_000n, 2)).toBe("2.01");
    expect(fromMicro(-2_005_000n, 2)).toBe("-2.01");
    expect(roundDecimal("0.125", 2)).toBe("0.13");
    expect(roundDecimal("41.666667", 2)).toBe("41.67");
    expect(roundDecimal("19.5", 0)).toBe("20");
    // 0.1 + 0.2 is exact here.
    expect(sumDecimals(["0.1", "0.2"])).toBe("0.300000");
  });

  it("multiplies by whole units and compares", () => {
    expect(timesQuantity("2.480000", 100)).toBe("248.000000");
    expect(timesQuantity("0.416667", 12)).toBe("5.000004");
    expect(compareDecimal("272.80", "272.8")).toBe(0);
    expect(compareDecimal("8.33", "15")).toBe(-1);
    expect(compareDecimal("x", "1")).toBeNull();
  });

  it("works out margin on price and markup on cost", () => {
    expect(marginPercent("320.00", "248.000000")).toBe("22.50");
    expect(markupPercent("320.00", "248.000000")).toBe("29.03");
    expect(marginPercent("360.00", "330.000000")).toBe("8.33");
    expect(marginPercent("0", "1")).toBeNull();
    expect(marginFlagged("8.33", "15")).toBe(true);
    expect(marginFlagged("15.00", "15")).toBe(false);
    expect(marginFlagged(null, "15")).toBe(false);
  });

  it("formats shillings and percentages", () => {
    expect(formatKes("18400000")).toBe("KES 18,400,000.00");
    expect(formatKes("248.000000")).toBe("KES 248.00");
    expect(formatKes("-18.3")).toBe("− KES 18.30");
    expect(formatKes(null)).toBe("—");
    expect(formatKesCompact("18437250.00")).toBe("KES 18.4M");
    expect(formatKesCompact("950249.99")).toBe("KES 950.2K");
    expect(formatKesCompact("2000000")).toBe("KES 2M");
    expect(formatKesCompact("14402.60")).toBe("KES 14,402.60");
    expect(formatPercent("22.50")).toBe("22.5%");
    expect(formatPercent("10.00")).toBe("10%");
    expect(formatPercent("-3.10")).toBe("−3.1%");
    expect(formatPercent(null)).toBe("—");
  });
});

const price = (over: Partial<SkuPrice>): SkuPrice => ({
  id: over.id ?? "p",
  level: "wholesale",
  unit_code: "box",
  base_quantity: 100,
  price: "320.00",
  effective_from: "2026-10-01",
  price_change_id: "c",
  price_change_number: 1,
  approved_by: "u",
  approved_by_name: "Approver",
  approved_at: "2026-10-01T07:00:00Z",
  ...over,
});

const prices = (in_force: SkuPrice[]): SkuPrices => ({
  sku_id: "s",
  stock_code: "SKU-1",
  sku_label: "SKU",
  product_id: "p",
  product_label: "Product",
  as_of: "2026-12-06",
  units: [
    { unit_code: "tablet", unit_name: "tablet", base_quantity: 1 },
    { unit_code: "strip", unit_name: "strip", base_quantity: 10 },
    { unit_code: "box", unit_name: "box", base_quantity: 100 },
  ],
  in_force,
  scheduled: [],
});

describe("pricing reads", () => {
  it("shows costs in the unit wholesale is sold in, else the largest sale unit", () => {
    const strip = price({ id: "r", level: "retail", unit_code: "strip", base_quantity: 10 });
    const box = price({ id: "w" });
    expect(referenceUnit(prices([strip, box]))).toEqual({ code: "box", baseQuantity: 100 });
    expect(referenceUnit(prices([strip]))).toEqual({ code: "box", baseQuantity: 100 });
    expect(headlineWholesale(prices([strip, box]))?.id).toBe("w");
    expect(headlineWholesale(prices([strip]))).toBeNull();
    expect(sortPrices([strip, box]).map((p) => p.id)).toEqual(["w", "r"]);
    expect(costFor("2.480000", 100)).toBe("248.00");
    expect(costFor(null, 100)).toBeNull();
  });

  it("names requests, receipts and the price change route", () => {
    expect(priceChangeNumber(12)).toBe("PCR-00012");
    expect(receiptRef(205)).toBe("GRN-00205");
    expect(receiptRef(null)).toBeNull();
    expect(priceChangePath("abc")).toBe("/products/p/abc/price-change/new");
    const settings = {
      markup_basis: "markup" as const,
      min_markup_main_to_branch: "2",
      min_markup_branch_selling: "10",
      margin_flag_below: "15",
      rounding: "half_up_whole_shilling" as const,
    };
    expect(isFlagged("14.99", settings)).toBe(true);
    expect(isFlagged("14.99", null)).toBe(false);
  });
});
