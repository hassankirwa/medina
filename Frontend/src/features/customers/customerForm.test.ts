import { describe, expect, it } from "vitest";
import {
  blankAddress,
  blankContact,
  changePurpose,
  checkForm,
  emptyForm,
  KRA_PIN_MESSAGE,
  makeDefault,
  makePrimary,
  normalizePhone,
  removeAddress,
  toRequest,
  validKraPin,
  type CustomerForm,
} from "./customerForm";

const filled = (): CustomerForm => ({
  ...emptyForm("branch-1"),
  name: "Coast Care Pharmacy Ltd",
  payment_terms: "days30",
  contacts: [
    { ...blankContact("orders"), name: "Amina Hassan", phone: "0712 000 412", is_primary: true },
  ],
  addresses: [{ ...blankAddress(), label: "Main shop", address: "Links Road", is_default: true }],
});

describe("KRA PIN and phone checks", () => {
  it("accepts a letter, 9 digits and a letter, in any case", () => {
    expect(validKraPin("P051234567X")).toBe(true);
    expect(validKraPin(" p051234567x ")).toBe(true);
    expect(validKraPin("P05123456")).toBe(false);
    expect(validKraPin("0051234567X")).toBe(false);
  });

  it("normalizes the common Kenyan forms to +254", () => {
    expect(normalizePhone("0712 345 678")).toBe("+254712345678");
    expect(normalizePhone("+254 712-345-678")).toBe("+254712345678");
    expect(normalizePhone("254712345678")).toBe("+254712345678");
    expect(normalizePhone("712345678")).toBe("+254712345678");
    expect(normalizePhone("0012345678")).toBeNull();
    expect(normalizePhone("07123")).toBeNull();
    expect(normalizePhone("call me")).toBeNull();
  });
});

describe("checkForm", () => {
  it("passes a complete customer", () => {
    expect(checkForm(filled())).toEqual({});
  });

  it("names the KRA PIN shape and a missing home branch and terms", () => {
    const e = checkForm({
      ...filled(),
      kra_pin: "P05123456",
      home_branch_id: "",
      payment_terms: "",
    });
    expect(e.kra_pin).toBe(KRA_PIN_MESSAGE);
    expect(e.home_branch_id).toMatch(/home branch/);
    expect(e.payment_terms).toMatch(/payment terms/);
  });

  it("lets a walk-in account go without a home branch", () => {
    expect(checkForm({ ...filled(), customer_type: "walk_in", home_branch_id: "" })).toEqual({});
  });

  it("flags a second primary contact for the same purpose, with the API's path", () => {
    const f = filled();
    f.contacts.push({ ...blankContact("orders"), name: "Rehema", is_primary: true });
    expect(checkForm(f)["contacts[1].is_primary"]).toMatch(/already primary/);
  });

  it("flags a bad phone and more than one default address", () => {
    const f = filled();
    f.contacts[0]!.phone = "12";
    f.addresses.push({
      ...blankAddress(),
      label: "Outlet",
      address: "Malindi Rd",
      is_default: true,
    });
    const e = checkForm(f);
    expect(e["contacts[0].phone"]).toMatch(/Kenyan number/);
    expect(e["addresses.is_default"]).toMatch(/one address/);
  });
});

describe("primary contacts and default address", () => {
  it("keeps one primary per purpose", () => {
    const rows = [
      { ...blankContact("orders"), is_primary: true },
      { ...blankContact("orders") },
      { ...blankContact("accounts"), is_primary: true },
    ];
    const next = makePrimary(rows, 1);
    expect(next.map((r) => r.is_primary)).toEqual([false, true, true]);
  });

  it("drops primary when moving to a purpose that already has one", () => {
    const rows = [
      { ...blankContact("orders"), is_primary: true },
      { ...blankContact("accounts"), is_primary: true },
    ];
    expect(changePurpose(rows, 1, "orders")[1]).toMatchObject({
      purpose: "orders",
      is_primary: false,
    });
    expect(changePurpose(rows, 1, "owner")[1]!.is_primary).toBe(true);
  });

  it("keeps exactly one default address", () => {
    const rows = [
      { ...blankAddress(), is_default: true },
      { ...blankAddress(), is_default: false },
    ];
    expect(makeDefault(rows, 1).map((r) => r.is_default)).toEqual([false, true]);
    expect(removeAddress(rows, 0)).toEqual([{ ...blankAddress(), is_default: true }]);
  });
});

describe("toRequest", () => {
  it("sends trimmed values, nulls for empty ones, and no home branch for walk-in", () => {
    const body = toRequest(
      { ...filled(), kra_pin: " p051234567x ", notes: "  ", customer_type: "walk_in" },
      { expected_version: 3, confirm_not_duplicate: true },
    );
    expect(body).toMatchObject({
      name: "Coast Care Pharmacy Ltd",
      kra_pin: "P051234567X",
      notes: null,
      home_branch_id: null,
      expected_version: 3,
      confirm_not_duplicate: true,
    });
    expect(body.contacts![0]).toMatchObject({ phone: "0712 000 412", email: null });
  });

  it("leaves the edit fields out of a create", () => {
    const body = toRequest(filled());
    expect(body).not.toHaveProperty("expected_version");
    expect(body).not.toHaveProperty("confirm_not_duplicate");
  });
});
