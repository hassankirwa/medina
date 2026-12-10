import { describe, expect, it } from "vitest";
import { ageingTotals, bySupplier, runCount, sign, statementAmount, sum } from "./runs";
import type { AgeingRow, PayableBill } from "./runsApi";

const bill = (supplier: string, balance: string, code = "BILL-2026-00001"): PayableBill => ({
  bill_id: `${supplier}-${code}`,
  code,
  supplier_id: supplier,
  supplier_code: supplier.toUpperCase(),
  supplier_name: supplier === "g" ? "GSK Kenya" : "Dawa Ltd",
  supplier_invoice: "INV-1",
  bill_date: "2026-12-01",
  due_date: "2026-12-15",
  balance_due: balance,
});

describe("sum", () => {
  it("adds in whole cents, never a float", () => {
    expect(sum(["0.10", "0.20"])).toBe("0.30");
    expect(sum(["170400.00", "51150.00"])).toBe("221550.00");
    expect(sum(["100.00", "-108.50"])).toBe("-8.50");
    expect(sum([])).toBe("0.00");
  });

  it("tells the sign", () => {
    expect([sign("12.00"), sign("0.00"), sign("-0.01")]).toEqual([1, 0, -1]);
  });
});

describe("bySupplier", () => {
  it("groups bills by supplier, by name, with each total", () => {
    const groups = bySupplier([
      bill("g", "152000.00", "BILL-2026-00050"),
      bill("d", "41300.00"),
      bill("g", "18400.00", "BILL-2026-00046"),
    ]);
    expect(groups.map((g) => [g.supplier_name, g.total, g.bills.length])).toEqual([
      ["Dawa Ltd", "41300.00", 1],
      ["GSK Kenya", "170400.00", 2],
    ]);
    expect(runCount(2, 3)).toBe("2 suppliers · 3 bills");
    expect(runCount(1, 1)).toBe("1 supplier · 1 bill");
  });
});

describe("ageingTotals", () => {
  it("sums each band", () => {
    const row = (n: string, d: string): AgeingRow => ({
      supplier_id: n,
      supplier_code: n,
      supplier_name: n,
      not_due: n,
      days_1_30: d,
      days_31_60: "0.00",
      days_61_90: "0.00",
      over_90: "0.00",
      unallocated: "0.00",
      balance: sum([n, d]),
    });
    const t = ageingTotals([row("152000.00", "18400.00"), row("41300.00", "9850.00")]);
    expect([t.not_due, t.days_1_30, t.balance]).toEqual(["193300.00", "28250.00", "221550.00"]);
  });
});

describe("statementAmount", () => {
  it("reads what people type", () => {
    expect(statementAmount("266,350.00")).toBe("266350.00");
    expect(statementAmount(" -300 ")).toBe("-300");
    expect(statementAmount("")).toBe("");
    expect(statementAmount("12.345")).toBeNull();
    expect(statementAmount("abc")).toBeNull();
  });
});
