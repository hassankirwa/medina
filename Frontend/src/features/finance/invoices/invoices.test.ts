import { describe, expect, it } from "vitest";
import { personas } from "../../../mocks/personas";
import {
  cents,
  creditAccess,
  creditSteps,
  fromCents,
  invoiceAccess,
  issueInRuns,
  paymentState,
  reasonsFor,
  vatByCode,
  type CreditNote,
} from "./invoices";

const me = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return p.me;
};

describe("invoiceAccess", () => {
  it("lets finance invoice and the director and auditor read", () => {
    expect(invoiceAccess(me("finance"))).toEqual({ read: true, manage: true });
    expect(invoiceAccess(me("director"))).toEqual({ read: true, manage: false });
    expect(invoiceAccess(me("auditor"))).toEqual({ read: true, manage: false });
    expect(invoiceAccess(me("supervisor"))).toEqual({ read: false, manage: false });
  });
});

describe("creditAccess and reasons", () => {
  it("gives a supervisor damage and short delivery at their site, finance every reason", () => {
    const sup = creditAccess(me("supervisor"));
    expect(sup.raise && sup.read && !sup.finance && !sup.approve).toBe(true);
    expect(sup.raiseBranches).toHaveLength(1);
    expect(reasonsFor(sup)).toEqual(["damage", "short_delivery"]);
    expect(reasonsFor(creditAccess(me("finance")))).toContain("price_correction");
    expect(creditAccess(me("director")).approve).toBe(true);
    expect(creditAccess(me("agent")).read).toBe(false);
  });

  it("lets the maker submit, a director other than the maker decide, maker or finance cancel", () => {
    const finance = me("finance");
    const director = me("director");
    const note = { status: "awaiting_approval", created_by: finance.user_id } as CreditNote;
    expect(creditSteps(note, creditAccess(director), director)).toEqual(["approve", "send_back"]);
    expect(creditSteps(note, creditAccess(finance), finance)).toEqual(["cancel"]);
    const back = { ...note, status: "sent_back" } as CreditNote;
    expect(creditSteps(back, creditAccess(finance), finance)).toEqual(["submit", "cancel"]);
    const posted = { ...note, status: "posted" } as CreditNote;
    expect(creditSteps(posted, creditAccess(director), director)).toEqual([]);
  });
});

describe("money and VAT", () => {
  it("adds decimal strings as cents", () => {
    expect(cents("1856.00")).toBe(185_600);
    expect(cents("-0.5")).toBe(-50);
    expect(fromCents(185_601)).toBe("1856.01");
    expect(fromCents(-5)).toBe("-0.05");
  });

  it("groups VAT by code in first-seen order", () => {
    expect(
      vatByCode([
        { tax_code: "S16", tax_rate: "16", net: "100.00", vat: "16.00" },
        { tax_code: "Z0", tax_rate: "0", net: "50.00", vat: "0.00" },
        { tax_code: "S16", tax_rate: "16", net: "10.10", vat: "1.62" },
      ]),
    ).toEqual([
      { code: "S16", rate: "16", net: "110.10", vat: "17.62" },
      { code: "Z0", rate: "0", net: "50.00", vat: "0.00" },
    ]);
  });

  it("reads paid, part paid and unpaid from what is still due", () => {
    const i = (balance_due: string | null, status = "issued" as const) => ({
      status,
      gross: "100.00",
      balance_due,
    });
    expect(paymentState(i("0.00"))?.label).toBe("Paid");
    expect(paymentState(i("40.00"))?.label).toBe("Part paid");
    expect(paymentState(i("100.00"))?.label).toBe("Unpaid");
    expect(paymentState({ status: "draft", gross: "100.00", balance_due: null })).toBeNull();
  });
});

describe("issueInRuns", () => {
  it("issues more than 100 in runs of 100 under their own keys and merges the results", async () => {
    const ids = Array.from({ length: 250 }, (_, i) => `inv-${i}`);
    const calls: Array<{ size: number; key: string }> = [];
    const results = await issueInRuns(ids, "k", async (run, key) => {
      calls.push({ size: run.length, key });
      return run.map((id) => ({ id, outcome: "issued" }) as never);
    });
    expect(calls).toEqual([
      { size: 100, key: "k-0" },
      { size: 100, key: "k-1" },
      { size: 50, key: "k-2" },
    ]);
    expect(results.map((r) => (r as { id: string }).id)).toEqual(ids);
  });

  it("sends one run under the key itself", async () => {
    const keys: string[] = [];
    await issueInRuns(["a", "b"], "k", async (_, key) => {
      keys.push(key);
      return [];
    });
    expect(keys).toEqual(["k"]);
  });
});
