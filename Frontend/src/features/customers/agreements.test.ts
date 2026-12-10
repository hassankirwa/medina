import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import {
  agreementAccess,
  agreementBody,
  agreementStatusText,
  agreementStep,
  apiAgreementErrors,
  checkAgreement,
  checkAmendment,
  hasErrors,
  sourceText,
  type AgreementForm,
  type AgreementLineForm,
  type AgreementSummary,
} from "./agreements";

const me = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return p.me;
};

const TODAY = "2026-12-07";
const line = (over: Partial<AgreementLineForm> = {}): AgreementLineForm => ({
  key: "k1",
  sku_id: "sku-1",
  sku_label: "Paracetamol 500 mg",
  unit_code: "box",
  price: "280.00",
  ...over,
});
const form = (over: Partial<AgreementForm> = {}): AgreementForm => ({
  customer_id: "c1",
  branch_id: "b1",
  valid_from: TODAY,
  valid_to: "2027-03-31",
  reason: "Volume commitment",
  lines: [line()],
  ...over,
});

describe("checkAgreement", () => {
  it("accepts a complete agreement", () => {
    expect(hasErrors(checkAgreement(form(), TODAY))).toBe(false);
  });

  it("names every missing field", () => {
    const e = checkAgreement(
      form({ customer_id: "", branch_id: "", valid_to: "", reason: " ", lines: [] }),
      TODAY,
    );
    expect(e).toMatchObject({
      customer_id: "Choose the customer.",
      branch_id: "Choose the selling site.",
      valid_to: "Choose the last day.",
      reason: "Say why this customer gets these prices.",
      lines: "Add at least one price.",
    });
  });

  it("refuses a start in the past, beyond a year, and an end before the start", () => {
    expect(checkAgreement(form({ valid_from: "2026-12-06" }), TODAY).valid_from).toBe(
      "The agreement can't start in the past.",
    );
    expect(
      checkAgreement(form({ valid_from: "2027-12-09", valid_to: "2028-01-01" }), TODAY).valid_from,
    ).toBe("Start within a year from today.");
    expect(checkAgreement(form({ valid_to: "2026-12-01" }), TODAY).valid_to).toBe(
      "The last day is before the first.",
    );
  });

  it("checks each row: unit, price, duplicates", () => {
    const e = checkAgreement(
      form({
        lines: [
          line({ key: "a" }),
          line({ key: "b" }),
          line({ key: "c", unit_code: "" }),
          line({ key: "d", unit_code: "strip", price: "abc" }),
          line({ key: "e", unit_code: "tube", price: "0" }),
        ],
      }),
      TODAY,
    );
    expect(e.line?.a).toBeUndefined();
    expect(e.line?.b).toBe("This product and unit are already in the agreement.");
    expect(e.line?.c).toBe("Choose a unit.");
    expect(e.line?.d).toBeTruthy();
    expect(e.line?.e).toBeTruthy();
    expect(hasErrors(e)).toBe(true);
  });
});

describe("checkAmendment", () => {
  const period = { valid_from: "2026-12-01", valid_to: "2027-03-31" };
  const amend = (effective_from: string) =>
    checkAmendment(
      { effective_from, reason: "Supplier price rise", lines: [line()] },
      period,
      TODAY,
    );

  it("accepts a date from today inside the period", () => {
    expect(hasErrors(amend(TODAY))).toBe(false);
    expect(hasErrors(amend("2027-03-31"))).toBe(false);
  });

  it("refuses a date in the past or after the period", () => {
    expect(amend("2026-12-02").valid_from).toBe("New prices can't start in the past.");
    expect(amend("2027-04-01").valid_from).toBe("That is after the agreement ends.");
    expect(amend("").valid_from).toBe("Choose when the new prices start.");
  });

  it("refuses a date before a later-starting agreement begins", () => {
    const e = checkAmendment(
      { effective_from: TODAY, reason: "r", lines: [line()] },
      { valid_from: "2027-01-01", valid_to: "2027-06-30" },
      TODAY,
    );
    expect(e.valid_from).toBe("That is before the agreement starts.");
  });
});

describe("bodies and API errors", () => {
  it("trims the reason and prices, keeping exact decimal strings", () => {
    const b = agreementBody(form({ reason: "  Volume  ", lines: [line({ price: " 26.50 " })] }));
    expect(b.reason).toBe("Volume");
    expect(b.lines).toEqual([{ sku_id: "sku-1", unit_code: "box", price: "26.50" }]);
  });

  it("maps field paths onto the form's rows", () => {
    const lines = [line({ key: "x" }), line({ key: "y", unit_code: "strip" })];
    const e = apiAgreementErrors(
      [
        { field: "lines[1].price", message: "Too many decimals" },
        { field: "effective_from", message: "Outside the period" },
        { field: "reason", message: "Required" },
        { field: "unknown", message: "ignored" },
      ],
      lines,
    );
    expect(e).toEqual({
      line: { y: "Too many decimals" },
      valid_from: "Outside the period",
      reason: "Required",
    });
  });
});

describe("labels", () => {
  const summary = (over: Partial<AgreementSummary>) =>
    ({
      status: "active",
      open_amendment: false,
      open_change_id: null,
      ...over,
    }) as AgreementSummary;

  it("says an amendment is waiting over the agreement's own status", () => {
    expect(agreementStatusText(summary({}))).toBe("Active");
    expect(agreementStatusText(summary({ status: "scheduled" }))).toBe("Approved · starts later");
    expect(agreementStatusText(summary({ open_amendment: true }))).toBe(
      "Amendment awaiting approval",
    );
  });

  it("names the price source", () => {
    expect(sourceText({ source: "agreement", source_label: "AG-0003" })).toBe("Agreement AG-0003");
    expect(sourceText({ source: "branch", source_label: "Mombasa branch list" })).toBe(
      "Mombasa branch list",
    );
    expect(sourceText({ source: "organization", source_label: "Organization list" })).toBe(
      "Organization list",
    );
    expect(sourceText({ source: null, source_label: null })).toBe("No price");
  });

  it("puts the step track on the open request first", () => {
    expect(agreementStep(summary({ status: "draft" }), null)).toBe("draft");
    expect(agreementStep(summary({ status: "awaiting_approval" }), null)).toBe("submitted");
    expect(agreementStep(summary({ status: "scheduled" }), null)).toBe("approved");
    expect(agreementStep(summary({}), null)).toBe("active");
    expect(agreementStep(summary({ open_amendment: true, open_change_id: "c" }), "submitted")).toBe(
      "submitted",
    );
  });
});

describe("agreementAccess", () => {
  it("lets finance manage and approve, the director approve, telesales only read", () => {
    expect(agreementAccess(me("finance"))).toEqual({
      read: true,
      manage: true,
      approve: true,
      cost: true,
    });
    expect(agreementAccess(me("director"))).toMatchObject({
      read: true,
      manage: false,
      cost: true,
    });
    expect(agreementAccess(me("agent"))).toEqual({
      read: true,
      manage: false,
      approve: false,
      cost: false,
    });
  });
});
