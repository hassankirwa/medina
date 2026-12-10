import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import { nameKey } from "../../mocks/customers";
import { customerAccess, daysLabel, historyLabel, isCustomerTab, statusActions } from "./labels";

const me = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return p.me;
};
const MOMBASA = "00000000-0000-4000-8000-0000000000b2";
const KISUMU = "00000000-0000-4000-8000-0000000000b3";

describe("customerAccess", () => {
  it("lets telesales read and edit at their branches only", () => {
    const a = customerAccess(me("agent"));
    expect(a.read).toBe(true);
    expect(a.create).toBe(true);
    expect(a.edit(MOMBASA)).toBe(true);
    expect(a.edit(KISUMU)).toBe(false);
    expect(a.hold(MOMBASA)).toBe(false);
    expect(a.block).toBe(false);
  });

  it("lets the head of Mombasa hold Mombasa customers and the director block", () => {
    expect(customerAccess(me("head")).hold(MOMBASA)).toBe(true);
    expect(customerAccess(me("head")).hold(KISUMU)).toBe(false);
    const director = customerAccess(me("director"));
    expect(director.block).toBe(true);
    expect(director.create).toBe(false);
  });

  it("treats a walk-in account (no home) as any branch", () => {
    expect(customerAccess(me("agent")).edit(null)).toBe(true);
    expect(customerAccess(me("warehouse")).edit(null)).toBe(false);
  });

  it("gives finance read and hold, and the warehouse nothing", () => {
    expect(customerAccess(me("finance"))).toMatchObject({ read: true, create: false });
    expect(customerAccess(me("finance")).hold(KISUMU)).toBe(true);
    expect(customerAccess(me("warehouse")).read).toBe(false);
  });
});

describe("statusActions", () => {
  it("offers hold, release, block and unblock by status and permission", () => {
    const all = { hold: true, block: true };
    expect(statusActions("active", all).map((a) => a.label)).toEqual(["Put on hold", "Block"]);
    expect(statusActions("on_hold", all).map((a) => a.label)).toEqual(["Release hold", "Block"]);
    expect(statusActions("blocked", all).map((a) => a.label)).toEqual(["Unblock"]);
    expect(statusActions("blocked", { hold: true, block: false })).toEqual([]);
  });
});

describe("words", () => {
  it("labels history actions and delivery days", () => {
    expect(historyLabel("customer.held")).toBe("Put on hold");
    expect(historyLabel("customer.merged")).toBe("Merged");
    expect(daysLabel(["fri", "tue"])).toBe("Tue · Fri");
  });

  it("knows the detail tabs", () => {
    expect(isCustomerTab("credit")).toBe(true);
    expect(isCustomerTab("invoices")).toBe(false);
  });

  it("compares names without legal words, as the API does", () => {
    expect(nameKey("Coast Care Pharmacy Ltd")).toBe(nameKey("coast care pharmacy"));
    expect(nameKey("The Uhuru Clinic Co.")).toBe("uhuru clinic");
  });
});
