import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import { effectivePermissions } from "../me/access";
import { matchModules, moduleLink, modules, visibleModules } from "./modules";

const ids = (personaId: string) => {
  const p = personas.find((x) => x.id === personaId)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return visibleModules(effectivePermissions(p.me)).map((m) => m.id);
};

describe("visibleModules", () => {
  it("shows a telesales agent the selling modules and collections only", () => {
    expect(ids("agent")).toEqual(["sales", "customers", "products", "inventory", "finance"]);
  });

  it("shows the administrator (super administrator, organization only) every organization module", () => {
    expect(ids("admin")).toEqual([
      "my-tasks",
      "products",
      "pricing",
      "procurement",
      "suppliers",
      "planning",
      "finance",
      "reports",
      "user-admin",
      "audit",
      "settings",
    ]);
  });

  it("gives approvers a My Tasks inbox", () => {
    expect(ids("director")[0]).toBe("my-tasks");
    expect(ids("headmain")[0]).toBe("my-tasks");
    expect(ids("agent")).not.toContain("my-tasks");
    // Finance approves prices: the inbox lists their price changes.
    expect(ids("finance")).toContain("my-tasks");
    expect(moduleLink("my-tasks")).toEqual({ to: "/tasks" });
  });

  it("shows Finance to those who read or keep the books, the counter, and no one else", () => {
    for (const reader of ["finance", "director", "auditor", "superadmin"]) {
      expect(ids(reader)).toContain("finance");
    }
    // Heads of branch take payments at the counter (finance.counter).
    expect(ids("head")).toContain("finance");
    // Telesales follow up balances (finance.collections): the collections worklist.
    expect(ids("agent")).toContain("finance");
    expect(ids("warehouse")).not.toContain("finance");
    expect(moduleLink("finance")).toEqual({ to: "/finance" });
  });
});

describe("the Warehouse module", () => {
  it("shows for a head of branch, who checks the packing", () => {
    expect(visibleModules(new Set(["sales.order.approve_exception"])).map((m) => m.id)).toContain(
      "warehouse",
    );
  });
});

describe("the Sales module", () => {
  it("is one tile for telesales and sales orders, opening /sales", () => {
    expect(modules.map((m) => m.id)).not.toContain("telesales");
    expect(modules.map((m) => m.id)).not.toContain("sales-orders");
    expect(moduleLink("sales")).toEqual({ to: "/sales" });
    // Either right opens it: a call-desk agent or an order approver.
    expect(visibleModules(new Set(["sales.callback.manage"])).map((m) => m.id)).toEqual(["sales"]);
    expect(visibleModules(new Set(["sales.order.approve_exception"])).map((m) => m.id)).toContain(
      "sales",
    );
  });

  it("is found by the old module names", () => {
    expect(matchModules(modules, "telesales").map((m) => m.id)).toEqual(["sales"]);
    expect(matchModules(modules, "whatsapp").map((m) => m.id)).toEqual(["sales"]);
  });
});

describe("Settings", () => {
  it("opens Settings → Documents to finance readers, makers and approvers", () => {
    for (const reader of ["finance", "director", "auditor", "admin"]) {
      expect(ids(reader)).toContain("settings");
    }
    expect(ids("agent")).not.toContain("settings");
    expect(moduleLink("settings")).toEqual({ to: "/settings" });
    expect(matchModules(modules, "logo").map((m) => m.id)).toEqual(["settings"]);
  });
});

describe("matchModules", () => {
  it("matches labels and keywords, case-insensitively", () => {
    expect(matchModules(modules, "LPO").map((m) => m.id)).toEqual(["procurement"]);
    expect(matchModules(modules, "barcode").map((m) => m.id)).toEqual(["products"]);
    expect(matchModules(modules, "  ")).toHaveLength(modules.length);
  });
});
