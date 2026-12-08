import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import {
  balanceBody,
  bandsTotal,
  barTone,
  barWidth,
  checkBalance,
  checkLimitRequest,
  creditAccess,
  EMPTY_BALANCE,
  limitChange,
  overBy,
  usedOfLimit,
  type CreditSummary,
} from "./credit";

const me = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return p.me;
};

const summary = (s: Partial<CreditSummary>) =>
  ({
    credit_limit: null,
    used: "0.00",
    used_percent: null,
    over_limit: false,
    ...s,
  }) as CreditSummary;

describe("creditAccess", () => {
  it("gives finance manage, the director approve, super admin both, telesales neither", () => {
    expect(creditAccess(me("finance"))).toEqual({ manage: true, approve: false, detail: true });
    expect(creditAccess(me("director"))).toEqual({ manage: false, approve: true, detail: true });
    expect(creditAccess(me("superadmin"))).toEqual({ manage: true, approve: true, detail: true });
    expect(creditAccess(me("agent"))).toEqual({ manage: false, approve: false, detail: false });
  });
});

describe("credit figures", () => {
  const lakeview = summary({
    credit_limit: "50000.00",
    used: "61200.00",
    used_percent: "122.4",
    over_limit: true,
  });
  it("shows used of limit, or cash only", () => {
    expect(usedOfLimit(lakeview)).toBe("61,200.00 / 50,000.00");
    expect(usedOfLimit(summary({}))).toBe("Cash only");
  });
  it("says how far over the limit, exactly", () => {
    expect(overBy(lakeview)).toBe("11200.00");
    expect(overBy(summary({ credit_limit: "100000.00", used: "94800.00" }))).toBeNull();
  });
  it("caps the bar and colours it by how full it is", () => {
    expect(barWidth(lakeview)).toBe(100);
    expect(barTone(lakeview)).toBe("bg-danger");
    expect(barTone(summary({ credit_limit: "100", used_percent: "94.8" }))).toBe("bg-warning");
    expect(barTone(summary({ credit_limit: "100", used_percent: "19" }))).toBe("bg-success");
  });
  it("describes a limit change with its percent", () => {
    expect(limitChange("100000.00", "130000.00")).toBe("+30,000.00 (+30%)");
    expect(limitChange("40000.00", "30000")).toBe("−10,000.00 (−25%)");
    expect(limitChange(null, "20000")).toBe("+20,000.00");
    // Rounded half up in exact integers: 0.35% is 0.4%, not a float's 0.3%; 0.1497% is 0.1%.
    expect(limitChange("100000.00", "100350.00")).toBe("+350.00 (+0.4%)");
    expect(limitChange("300000.00", "300449.00")).toBe("+449.00 (+0.1%)");
  });
});

describe("checkLimitRequest", () => {
  it("needs an amount that differs from the current limit, and a reason", () => {
    expect(checkLimitRequest({ requested_limit: "", reason: "" }, "40000.00")).toEqual({
      requested_limit: "Enter the new limit.",
      reason: "Give a reason.",
    });
    expect(
      checkLimitRequest({ requested_limit: "40,000", reason: "x" }, "40000.00").requested_limit,
    ).toBe("That is the current limit.");
    expect(checkLimitRequest({ requested_limit: "-5", reason: "x" }, null).requested_limit).toMatch(
      /zero or more/,
    );
    expect(checkLimitRequest({ requested_limit: "60,000", reason: "Growing" }, "40000.00")).toEqual(
      {},
    );
  });
});

describe("balances", () => {
  const form = {
    ...EMPTY_BALANCE,
    as_of: "2026-12-01",
    not_due: "82,400",
    days_31_60: "12400.5",
  };
  it("adds the bands into the balance", () => {
    expect(bandsTotal(form)).toBe("94800.50");
    expect(bandsTotal({ ...form, days_1_30: "abc" })).toBeNull();
  });
  it("refuses a future date and negative overdue bands", () => {
    expect(checkBalance(form, "2026-12-07")).toEqual({});
    expect(checkBalance({ ...form, as_of: "2026-12-08" }, "2026-12-07").as_of).toMatch(/future/);
    expect(checkBalance({ ...form, days_90_plus: "-1" }, "2026-12-07").days_90_plus).toMatch(
      /negative/,
    );
    // A credit note can leave the not-due band negative.
    expect(checkBalance({ ...form, not_due: "-100" }, "2026-12-07")).toEqual({});
  });
  it("sends every band with two decimals and the total", () => {
    expect(balanceBody({ ...form, note: "  " })).toEqual({
      as_of: "2026-12-01",
      balance: "94800.50",
      not_due: "82400.00",
      days_1_30: "0.00",
      days_31_60: "12400.50",
      days_61_90: "0.00",
      days_90_plus: "0.00",
      note: null,
    });
  });
});
