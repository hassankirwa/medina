import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";
import { licenceStatus } from "../../mocks/customers";
import { personas } from "../../mocks/personas";
import type { Customer } from "./api";
import { LicencePill } from "./CustomerChip";
import { CUSTOMER_TAB_REGISTRY, tabToShow, visibleTabs } from "./customerTabs";
import { creditLine, filterContacts, licenceWarning } from "./hub";

const me = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return p.me;
};

describe("customer tab registry", () => {
  it("shows built tabs the user may read, in order; calls for those who work calls", () => {
    const ids = visibleTabs(me("agent")).map((t) => t.id);
    expect(ids).toEqual([
      "overview",
      "orders",
      "calls",
      "pricing",
      "credit",
      "documents",
      "history",
    ]);
    expect(visibleTabs(me("finance")).map((t) => t.id)).not.toContain("calls");
    expect(CUSTOMER_TAB_REGISTRY.map((t) => t.id)).toContain("orders");
  });

  it("shows nothing to someone who doesn't read customers", () => {
    expect(visibleTabs(me("warehouse"))).toEqual([]);
  });

  it("falls back to the first visible tab for one the user can't see", () => {
    const tabs = visibleTabs(me("finance"));
    expect(tabToShow("calls", tabs)).toBe("overview");
    expect(tabToShow("documents", tabs)).toBe("documents");
  });

  it("counts documents and active agreements from the summary", () => {
    const docs = CUSTOMER_TAB_REGISTRY.find((t) => t.id === "documents")!;
    const pricing = CUSTOMER_TAB_REGISTRY.find((t) => t.id === "pricing")!;
    const counts = {
      contacts: 4,
      addresses: 2,
      documents: 3,
      active_agreements: null,
      open_limit_request: false,
    };
    const s = { counts } as Parameters<NonNullable<typeof docs.count>>[0];
    expect(docs.count?.(s)).toBe(3);
    expect(pricing.count?.(s)).toBeNull();
  });
});

describe("licence warning", () => {
  it("warns 30 days ahead and flags an expired licence", () => {
    expect(licenceWarning("expiring", 20)).toEqual({
      text: "Licence expires in 20 days",
      tone: "warning",
    });
    expect(licenceWarning("expiring", 0)?.text).toBe("Licence expires today");
    expect(licenceWarning("expired", -3)).toEqual({
      text: "Licence expired 3 days ago",
      tone: "danger",
    });
    expect(licenceWarning("ok", 90)).toBeNull();
    expect(licenceWarning("none", null)).toBeNull();
  });

  it("matches the API's 30-day window, the expiry day included", () => {
    expect(licenceStatus(null, "2026-12-08")).toBe("none");
    expect(licenceStatus("2026-12-08", "2026-12-08")).toBe("expiring");
    expect(licenceStatus("2027-01-07", "2026-12-08")).toBe("expiring");
    expect(licenceStatus("2027-01-08", "2026-12-08")).toBe("ok");
    expect(licenceStatus("2026-12-07", "2026-12-08")).toBe("expired");
  });

  it("renders a pill only when there is something to say", () => {
    const { container, rerender } = render(<LicencePill status="ok" daysLeft={200} />);
    expect(container).toBeEmptyDOMElement();
    rerender(<LicencePill status="expiring" daysLeft={1} />);
    expect(screen.getByRole("status")).toHaveTextContent("Licence expires in 1 day");
  });
});

describe("picker rows and contacts", () => {
  it("says what credit is left, or cash only", () => {
    const base = {
      credit_limit: "100000.00",
      balance: "94800.00",
      balance_as_of: "2026-12-01",
      balance_from_ledger: false,
      open_orders: "0.00",
      used: "94800.00",
      available: "5200.00",
      overdue: "0.00",
      over_limit: false,
      used_percent: "94.8",
      pending_limit_request: null,
      ageing: null,
    };
    expect(creditLine(base)).toBe("KES 5,200.00 available");
    expect(creditLine({ ...base, over_limit: true })).toBe("Over the limit");
    expect(creditLine({ ...base, credit_limit: null })).toBe("Cash only");
  });

  it("filters contacts by name, purpose, email or phone digits", () => {
    const k = (name: string, purpose: "orders" | "accounts", phone: string | null) => ({
      id: name,
      name,
      purpose,
      phone,
      phone_normalized: phone ? `+254${phone.replace(/\D/g, "").slice(1)}` : null,
      email: null,
      is_primary: false,
      receives_statements: false,
      receives_invoices: false,
    });
    const list: Customer["contacts"] = [
      k("Amina Hassan", "orders", "0712 000 412"),
      k("Salim Omar", "accounts", null),
    ];
    expect(filterContacts(list, "salim").map((c) => c.name)).toEqual(["Salim Omar"]);
    expect(filterContacts(list, "accounts").map((c) => c.name)).toEqual(["Salim Omar"]);
    expect(filterContacts(list, "000 412").map((c) => c.name)).toEqual(["Amina Hassan"]);
    expect(filterContacts(list, " ")).toHaveLength(2);
  });
});

describe("customer picker", () => {
  it("finds a customer by a contact's name, shows status and credit, and can be changed", async () => {
    window.sessionStorage.setItem("medina.mock.persona", "finance");
    window.history.replaceState(null, "", "/customers/agreements/new");
    render(<App session={createMockSession()} />);
    const box = await screen.findByRole("combobox", { name: "Customer" });
    await userEvent.type(box, "salim");
    const options = await screen.findByRole("listbox", { name: "Matching customers" });
    const coast = await within(options).findByRole("option", { name: /Coast Care Pharmacy/ });
    expect(coast).toHaveTextContent("CUS-00118");
    expect(coast).toHaveTextContent("Active");
    await userEvent.click(coast);
    const chip = await screen.findByTestId("customer-chip");
    expect(chip).toHaveTextContent("Coast Care Pharmacy");
    await userEvent.click(screen.getByRole("button", { name: "Change" }));
    expect(await screen.findByRole("combobox", { name: "Customer" })).toHaveValue("");
  });
});
