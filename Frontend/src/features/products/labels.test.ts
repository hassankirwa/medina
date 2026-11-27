import { describe, expect, it } from "vitest";
import type { CatalogueRecord } from "./api";
import { actionLabel, approvalFor, formatStrength, recordTitle, unitFactor } from "./labels";

const base = {
  version: 2,
  created_by: "maker",
  created_at: "2026-11-20T08:00:00Z",
  updated_by: "maker",
  updated_at: "2026-11-20T08:00:00Z",
  submitted_by: "maker",
  submitted_at: "2026-11-20T09:00:00Z",
};
const ingredient = (patch: object = {}): CatalogueRecord =>
  ({
    entity: "ingredient",
    id: "i1",
    name: "Amoxicillin",
    status: "in_review",
    ...base,
    ...patch,
  }) as CatalogueRecord;

describe("formatStrength", () => {
  it("keeps the API's exact decimal text", () => {
    expect(formatStrength({ amount: "0.25", unit: "mg" })).toBe("0.25 mg");
  });
  it("shows per-volume strengths", () => {
    expect(formatStrength({ amount: "250", unit: "mg", per_amount: "5", per_unit: "ml" })).toBe(
      "250 mg / 5 ml",
    );
    expect(formatStrength({ amount: "1", unit: "g", per_amount: "1", per_unit: "ml" })).toBe(
      "1 g / ml",
    );
  });
  it("writes percent as %", () => {
    expect(formatStrength({ amount: "1", unit: "percent" })).toBe("1 %");
  });
});

describe("approvalFor (maker–checker)", () => {
  it("lets another steward approve a record in review", () => {
    expect(approvalFor(ingredient(), "checker")).toEqual({ allowed: true });
  });
  it.each(["created_by", "updated_by", "submitted_by"])("refuses when the user is %s", (field) => {
    const r = ingredient({ created_by: "x", updated_by: "x", submitted_by: "x", [field]: "me" });
    const a = approvalFor(r, "me");
    expect(a.allowed).toBe(false);
    expect(a.reason).toMatch(/Another steward must review it/);
  });
  it("only offers approval while in review", () => {
    expect(approvalFor(ingredient({ status: "draft" }), "checker").allowed).toBe(false);
    expect(approvalFor(ingredient({ status: "approved" }), "checker").allowed).toBe(false);
  });
});

describe("titles", () => {
  it("names a unit by its factor", () => {
    expect(unitFactor({ numerator: 100, denominator: 1 })).toBe("100");
    expect(unitFactor({ numerator: 1, denominator: 2 })).toBe("1/2");
    const uom = {
      entity: "sku_uom",
      unit_code: "pack",
      numerator: 100,
      denominator: 1,
    } as CatalogueRecord;
    expect(recordTitle(uom)).toBe("Pack = 100");
  });
  it("labels audit actions by their last word", () => {
    expect(actionLabel("catalogue.product.approved")).toBe("Approved");
  });
});
