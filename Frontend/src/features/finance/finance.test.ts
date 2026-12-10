import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import {
  amount,
  financeAccess,
  monthLabel,
  partnerLabel,
  recentMonths,
  sourceLabel,
} from "./finance";

const me = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return p.me;
};

describe("financeAccess", () => {
  it("lets finance keep the books and the director and auditor read them", () => {
    expect(financeAccess(me("finance"))).toEqual({ read: true, manage: true });
    expect(financeAccess(me("director"))).toEqual({ read: true, manage: false });
    expect(financeAccess(me("auditor"))).toEqual({ read: true, manage: false });
    expect(financeAccess(me("agent"))).toEqual({ read: false, manage: false });
  });
});

describe("amount", () => {
  it("groups thousands and keeps exactly two decimals without touching floats", () => {
    expect(amount("9500.00")).toBe("9,500.00");
    expect(amount("118600.5")).toBe("118,600.50");
    expect(amount("999999999999.99")).toBe("999,999,999,999.99");
    expect(amount("0.10")).toBe("0.10");
    expect(amount(null)).toBe("—");
  });
});

describe("labels", () => {
  it("names the source document, a reversal by the entry it reverses", () => {
    expect(sourceLabel({ source: { kind: "customer_payment", id: "x" }, reverses: null })).toBe(
      "Payment",
    );
    expect(
      sourceLabel({
        source: { kind: "entry_reversal", id: "x" },
        reverses: { id: "x", code: "JE-2026-01371", entry_date: "2026-12-04" },
      }),
    ).toBe("Reverses JE-2026-01371");
    expect(sourceLabel({ source: { kind: "fx_revaluation", id: "x" }, reverses: null })).toBe(
      "fx revaluation",
    );
  });

  it("names one partner, counts several, dashes none", () => {
    expect(partnerLabel({ partner_name: "Coast Care Pharmacy", partner_count: 1 })).toBe(
      "Coast Care Pharmacy",
    );
    expect(partnerLabel({ partner_name: null, partner_count: 2 })).toBe("2 customers or suppliers");
    expect(partnerLabel({ partner_name: null, partner_count: 0 })).toBe("—");
  });

  it("lists recent months newest first across a year end", () => {
    expect(recentMonths("2026-02-14", 3)).toEqual(["2026-02", "2026-01", "2025-12"]);
    expect(monthLabel("2026-12")).toBe("Dec 2026");
  });
});
