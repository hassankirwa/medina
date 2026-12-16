import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import type { OrderStatus } from "./api";
import {
  channelEntry,
  holdRanOut,
  initials,
  mailtoLink,
  matchOrders,
  orderProgress,
  reachOf,
  rowActions,
  type RowRights,
} from "./orderView";
import { ORDER_STATUSES } from "./orders";
import { mayOpen, salesHome, salesTabs } from "./salesTabs";

const NOW = new Date("2026-12-15T10:00:00Z");
const LATER = "2026-12-15T12:00:00Z";
const EARLIER = "2026-12-15T09:00:00Z";

const row = (status: OrderStatus, patch: Record<string, unknown> = {}) => ({
  status,
  hold_expires_at: null as string | null,
  backordered_lines: 0,
  pending_exceptions: 0,
  ...patch,
});

const ALL: RowRights = { create: true, confirm: true, calls: true };
const NONE: RowRights = { create: false, confirm: false, calls: false };
const REACH = { email: "orders@coastcare.example", phone: "0712 000 412" };

describe("rowActions: statuses × rights", () => {
  it("always offers View and the summary, whatever the rights", () => {
    for (const s of ORDER_STATUSES) {
      const a = rowActions(row(s), NONE, undefined, NOW);
      expect(a[0]).toBe("view");
      expect(a).toContain("summary");
      expect(a).not.toContain("cancel");
      expect(a).not.toContain("edit");
      expect(a).not.toContain("review");
      expect(a).not.toContain("call");
    }
  });

  it("a draft is edited, reviewed and cancelled by the create right, not the confirm right", () => {
    expect(rowActions(row("draft"), ALL, REACH, NOW)).toEqual([
      "view",
      "call",
      "email",
      "whatsapp",
      "edit",
      "review",
      "summary",
      "cancel",
    ]);
    const confirmOnly = rowActions(row("draft"), { ...NONE, confirm: true }, undefined, NOW);
    expect(confirmOnly).toEqual(["view", "summary"]);
  });

  it("a placed order is cancelled by the confirm right while it can still have open units", () => {
    const confirm = { ...NONE, confirm: true };
    for (const s of ["awaiting_approval", "confirmed", "picking", "packed"] as const)
      expect(rowActions(row(s, { hold_expires_at: LATER }), confirm, undefined, NOW)).toContain(
        "cancel",
      );
    for (const s of ["delivered", "cancelled"] as const)
      expect(rowActions(row(s), confirm, undefined, NOW)).not.toContain("cancel");
    expect(rowActions(row("dispatched"), confirm, undefined, NOW)).not.toContain("cancel");
    expect(
      rowActions(row("partly_delivered", { backordered_lines: 1 }), confirm, undefined, NOW),
    ).toContain("cancel");
    // The create right alone doesn't cancel a placed order.
    expect(rowActions(row("confirmed"), { ...NONE, create: true }, undefined, NOW)).not.toContain(
      "cancel",
    );
  });

  it("an order whose hold ran out is reviewed again by the confirm right", () => {
    const expired = row("awaiting_approval", { hold_expires_at: EARLIER });
    expect(holdRanOut(expired, NOW)).toBe(true);
    expect(rowActions(expired, { ...NONE, confirm: true }, undefined, NOW)).toContain("review");
    expect(rowActions(expired, { ...NONE, create: true }, undefined, NOW)).not.toContain("review");
    const held = row("awaiting_approval", { hold_expires_at: LATER });
    expect(rowActions(held, ALL, undefined, NOW)).not.toContain("review");
    expect(rowActions(held, ALL, undefined, NOW)).not.toContain("edit");
  });

  it("calls need the call desk; email and WhatsApp need the customer's contact", () => {
    expect(rowActions(row("confirmed"), { ...NONE, calls: true }, undefined, NOW)).toContain(
      "call",
    );
    expect(rowActions(row("cancelled"), { ...NONE, calls: true }, undefined, NOW)).not.toContain(
      "call",
    );
    expect(rowActions(row("confirmed"), NONE, { email: "a@b.c", phone: null }, NOW)).toEqual([
      "view",
      "email",
      "summary",
    ]);
    expect(rowActions(row("confirmed"), NONE, { email: null, phone: "0712" }, NOW)).toEqual([
      "view",
      "whatsapp",
      "summary",
    ]);
  });
});

describe("contacts and links", () => {
  const contact = (patch: Record<string, unknown>) => ({
    id: "x",
    is_primary: false,
    name: "Someone",
    purpose: "orders" as never,
    receives_invoices: false,
    receives_statements: false,
    ...patch,
  });

  it("speaks to the primary contact, borrowing an email or phone from another", () => {
    expect(
      reachOf([
        contact({ name: "Accounts", email: "acc@x.ke" }),
        contact({ name: "Amina Hassan", is_primary: true, phone: "0712 000 412" }),
      ]),
    ).toEqual({ name: "Amina Hassan", email: "acc@x.ke", phone: "0712 000 412" });
    expect(reachOf([])).toEqual({ name: null, email: null, phone: null });
  });

  it("makes initials and a mailto with the order number", () => {
    expect(initials("Coast Care Pharmacy")).toBe("CC");
    expect(initials("  uhuru ")).toBe("U");
    const link = mailtoLink("a@b.ke", {
      reference: "SO-00042",
      customer_name: "Coast Care",
      total: "4340.00",
    });
    expect(link).toMatch(/^mailto:a@b\.ke\?subject=Your%20order%20SO-00042&body=/);
    expect(decodeURIComponent(link)).toContain("Total KES 4,340.00 excl. VAT");
  });

  it("names the channel and how the order came in", () => {
    expect(channelEntry("whatsapp", "WA-02418")).toBe("WhatsApp · Manual entry");
    expect(channelEntry("phone", "CALL-00412")).toBe("Phone · Call desk");
    expect(channelEntry("phone", null)).toBe("Phone · Manual entry");
    expect(channelEntry("walk_in")).toBe("Walk-in · Counter");
  });

  it("finds orders by number, customer, reference or creator", () => {
    const o = (reference: string, customer_name: string) => ({
      reference,
      customer_name,
      customer_code: "CUS-1",
      source_reference: "WA-1",
      created_by_name: "Amina Yusuf",
    });
    const items = [o("SO-00001", "Coast Care"), o("SO-00002", "Uhuru Clinic")];
    expect(matchOrders(items, "uhuru").map((x) => x.reference)).toEqual(["SO-00002"]);
    expect(matchOrders(items, "so-0000")).toHaveLength(2);
    expect(matchOrders(items, " ")).toHaveLength(2);
  });
});

describe("orderProgress: the stepper from the status", () => {
  const line = (reserved: number, backordered: number) => ({
    reserved_quantity: reserved,
    backordered_quantity: backordered,
  });
  const order = (status: OrderStatus, lines = [line(10, 0)], patch = {}) => ({
    status,
    hold_expired: false,
    cancel_reason: null,
    lines,
    ...patch,
  });
  const current = (status: OrderStatus, lines?: ReturnType<typeof line>[]) =>
    orderProgress(order(status, lines)).steps?.find((s) => s.state === "current")?.label;

  it("shows a banner, not the stepper, before confirmation and when cancelled", () => {
    for (const s of ["draft", "awaiting_approval", "cancelled"] as const) {
      const p = orderProgress(order(s));
      expect(p.steps).toBeNull();
      expect(p.banner).not.toBeNull();
    }
    expect(
      orderProgress(order("awaiting_approval", undefined, { hold_expired: true })).banner?.title,
    ).toBe("The hold ran out");
    expect(
      orderProgress(order("cancelled", undefined, { cancel_reason: "Bought elsewhere" })).banner
        ?.text,
    ).toBe("Reason: Bought elsewhere");
  });

  it("confirmed: allocated when every line is reserved, awaiting allocation when one waits", () => {
    expect(current("confirmed")).toBe("Allocated");
    expect(current("confirmed", [line(10, 0), line(0, 5)])).toBe("Awaiting allocation");
    expect(orderProgress(order("confirmed", [line(10, 0), line(0, 5)])).summary.text).toBe(
      "Stock reserved · Awaiting allocation",
    );
    expect(orderProgress(order("confirmed")).summary).toEqual({
      tone: "success",
      text: "Stock reserved · Allocated",
    });
  });

  it("moves through picking, dispatch and delivery; no branch step", () => {
    expect(current("picking")).toBe("Picking");
    expect(current("packed")).toBe("Packed");
    expect(current("dispatched")).toBe("Dispatched");
    expect(current("partly_delivered")).toBe("Partly delivered");
    const done = orderProgress(order("delivered")).steps!;
    expect(done.every((s) => s.state === "done")).toBe(true);
    expect(done.map((s) => s.key)).toEqual([
      "confirmed",
      "allocation",
      "picking",
      "dispatched",
      "delivered",
    ]);
    const picking = orderProgress(order("picking")).steps!.map((s) => s.state);
    expect(picking).toEqual(["done", "done", "current", "todo", "todo"]);
  });
});

describe("the Sales module's tabs", () => {
  const me = (id: string) => {
    const p = personas.find((x) => x.id === id)!;
    if ("error" in p.me) throw new Error("not provisioned");
    return p.me;
  };

  it("gives an agent the call desk, orders and customers, landing on the desk", () => {
    const t = salesTabs(me("agent"));
    expect(t.desk && t.orders && t.callbacks && t.history && t.customers).toBe(true);
    expect(salesHome(t)).toBe("/telesales");
    expect(mayOpen(t, "calls")).toBe(true);
  });

  it("keeps the module closed to someone with neither calls nor orders", () => {
    const t = salesTabs(me("warehouse"));
    expect(mayOpen(t, "orders")).toBe(false);
    expect(mayOpen(t, "customers")).toBe(false);
    expect(salesHome({ ...t, desk: false, orders: true })).toBe("/sales/orders");
  });
});
