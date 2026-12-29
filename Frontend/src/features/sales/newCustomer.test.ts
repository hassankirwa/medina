import { describe, expect, it } from "vitest";
import { checkNewCustomer, NEW_CUSTOMER_TYPES, newCustomerRequest } from "./newCustomer";

const BRANCH = "00000000-0000-4000-8000-0000000000b1";
const typed = {
  name: " Lakeview Pharmacy ",
  customer_type: "pharmacy" as const,
  phone: "0712 345 678",
  location: " Kenyatta Street, opposite the bus park ",
};

describe("a new customer added from the order form", () => {
  it("asks for a name, a Kenyan phone number and where to deliver", () => {
    expect(checkNewCustomer(typed)).toEqual({});
    expect(checkNewCustomer({ ...typed, name: " ", phone: "", location: "" })).toEqual({
      name: "Enter the customer's name.",
      phone: "Enter a phone number.",
      location: "Say where to deliver.",
    });
    expect(checkNewCustomer({ ...typed, phone: "12345" }).phone).toMatch(/Kenyan number/);
  });

  it("is on cash terms, belongs to the order's branch and needs no licence", () => {
    const body = newCustomerRequest(typed, BRANCH);
    expect(body).toMatchObject({
      name: "Lakeview Pharmacy",
      customer_type: "pharmacy",
      home_branch_id: BRANCH,
      payment_terms: "cash",
      price_level: "wholesale",
      ppb_licence: null,
      ppb_licence_expires_on: null,
    });
    expect(body.contacts).toEqual([
      expect.objectContaining({
        name: "Lakeview Pharmacy",
        phone: "0712 345 678",
        is_primary: true,
      }),
    ]);
    expect(body.addresses).toEqual([
      expect.objectContaining({
        address: "Kenyatta Street, opposite the bus park",
        is_default: true,
      }),
    ]);
    expect("confirm_not_duplicate" in body).toBe(false);
    expect(newCustomerRequest(typed, BRANCH, true).confirm_not_duplicate).toBe(true);
  });

  it("prices a retail outlet at retail and offers no walk-in account", () => {
    expect(
      newCustomerRequest({ ...typed, customer_type: "retail_outlet" }, BRANCH).price_level,
    ).toBe("retail");
    expect(NEW_CUSTOMER_TYPES).not.toContain("walk_in");
  });
});
