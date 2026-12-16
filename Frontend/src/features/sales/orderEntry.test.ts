import { describe, expect, it } from "vitest";
import {
  attachmentProblem,
  eventItems,
  callClock,
  displayPhone,
  maskedPhone,
  entryChip,
  entryMode,
  entryTitle,
  eventLabel,
  inUnits,
  mayChangeDelivery,
  orderTotals,
  packLabel,
  people,
  samePhone,
  step,
  unitCount,
} from "./orderEntry";
import { rowActions } from "./orderView";

const live = { status: "in_progress" as const };

describe("entryMode: which header the order-entry page shows", () => {
  it("a live call decides: incoming or outgoing", () => {
    expect(entryMode("phone", { ...live, direction: "inbound" })).toBe("incoming");
    expect(entryMode("phone", { ...live, direction: "outbound" })).toBe("callback");
  });
  it("an ended call no longer shows the call bar", () => {
    expect(entryMode("phone", { status: "ended", direction: "inbound" })).toBe("manual");
  });
  it("without a call, the channel decides", () => {
    expect(entryMode("email")).toBe("email");
    expect(entryMode("whatsapp", null)).toBe("whatsapp");
    expect(entryMode("walk_in")).toBe("manual");
    expect(entryMode("other")).toBe("manual");
  });
  it("titles and chips follow the designs", () => {
    expect(entryTitle("incoming", { channel: "phone" })).toBe("New sales order");
    expect(entryTitle("callback", { channel: "phone", callback: true })).toBe("Callback order");
    expect(entryTitle("callback", { channel: "phone" })).toBe("Outgoing call order");
    expect(entryTitle("email", { channel: "email", reference: "SO-00041" })).toBe("Email order");
    expect(entryTitle("whatsapp", { channel: "whatsapp" })).toBe("WhatsApp order");
    expect(entryTitle("manual", { channel: "walk_in" })).toBe("Walk-in sale");
    expect(entryTitle("manual", { channel: "other" })).toBe("New order");
    expect(entryTitle("manual", { channel: "phone", reference: "SO-00040" })).toBe("Edit SO-00040");
    expect(entryChip("incoming", "phone")).toBe("Phone · Incoming call");
    expect(entryChip("callback", "phone")).toBe("Phone · Outgoing call");
    expect(entryChip("email", "email")).toBe("Email · Manual entry");
    expect(entryChip("whatsapp", "whatsapp")).toBe("WhatsApp · Manual entry");
    expect(entryChip("manual", "walk_in")).toBe("Walk-in · Counter");
  });
});

describe("the call bar", () => {
  it("formats the running time", () => {
    expect(callClock(0)).toBe("00:00");
    expect(callClock(204)).toBe("03:24");
    expect(callClock(72.9)).toBe("01:12");
    expect(callClock(3725)).toBe("1:02:05");
    expect(callClock(-5)).toBe("00:00");
  });
  it("shows a Kenyan number in international form and matches it however typed", () => {
    expect(displayPhone("0712 000 412")).toBe("+254 712 000 412");
    expect(displayPhone("+254712000412")).toBe("+254 712 000 412");
    expect(displayPhone("ext 12")).toBe("ext 12");
    expect(maskedPhone("0712 000 412")).toBe("+254 7XX XXX 412");
    expect(maskedPhone("+254 110 123 456")).toBe("+254 1XX XXX 456");
    expect(maskedPhone("ext 12")).toBe("ext 12");
    expect(samePhone("+254 712 000 412", "0712000412")).toBe(true);
    expect(samePhone("0712 000 412", "0712 000 413")).toBe(false);
    expect(samePhone("", "")).toBe(false);
  });
});

describe("the current order", () => {
  it("totals without a discount: the total is the subtotal", () => {
    expect(orderTotals(["3200.00", "1300.00"])).toEqual({
      subtotal: "4500.00",
      total: "4500.00",
      complete: true,
    });
    expect(orderTotals(["3200.00", null]).complete).toBe(false);
    expect(orderTotals([]).total).toBe("0.00");
  });
  it("speaks in the order unit", () => {
    expect(packLabel("tablet", 100, "box")).toBe("100 tablets / box");
    expect(packLabel("inhaler", 1, "inhaler")).toBe("inhaler");
    expect(inUnits(22_000, 100)).toBe(220);
    expect(inUnits(150, 100)).toBe(1);
    expect(inUnits(null, 100)).toBe(0);
    expect(unitCount(220, "box")).toBe("220 boxes");
    expect(unitCount(1, "box")).toBe("1 box");
    expect(unitCount(3, "strip")).toBe("3 strips");
  });
  it("steps whole units between 1 and a million", () => {
    expect(step("10", 1)).toBe("11");
    expect(step("1", -1)).toBe("1");
    expect(step("", 1)).toBe("1");
    expect(step("1000000", 1)).toBe("1000000");
  });
  it("lists me first, then members or the salespeople seen, keeping the chosen one", () => {
    const me = { id: "a1", name: "Amina Yusuf" };
    expect(
      people(
        me,
        undefined,
        [
          { id: "ac", name: "Daniel Ouma" },
          { id: "a1", name: "Amina Yusuf" },
          { id: null, name: "Nobody" },
        ],
        [{ id: "a5", name: "Mary Achieng" }],
      ),
    ).toEqual([me, { id: "ac", name: "Daniel Ouma" }, { id: "a5", name: "Mary Achieng" }]);
    expect(people(me, [{ id: "zz", name: "Zed" }], [{ id: "ac", name: "Daniel Ouma" }])).toEqual([
      me,
      { id: "zz", name: "Zed" },
    ]);
  });
});

describe("changing the delivery after confirmation", () => {
  it("follows the API's flag when the order has it", () => {
    expect(mayChangeDelivery({ status: "confirmed", can_change_delivery: false })).toBe(false);
    expect(mayChangeDelivery({ status: "packed", can_change_delivery: true })).toBe(true);
  });
  it("a list row goes by status and rights until the detail checks the run", () => {
    const rights = { create: true, confirm: false };
    for (const s of ["awaiting_approval", "confirmed", "picking", "packed"] as const)
      expect(mayChangeDelivery({ status: s }, rights)).toBe(true);
    for (const s of ["draft", "dispatched", "partly_delivered", "delivered", "cancelled"] as const)
      expect(mayChangeDelivery({ status: s }, rights)).toBe(false);
    expect(mayChangeDelivery({ status: "confirmed" }, { create: false, confirm: false })).toBe(
      false,
    );
  });
  it("the orders ⋯ menu offers it in the same states", () => {
    const row = (status: "confirmed" | "draft" | "dispatched") => ({
      status,
      hold_expires_at: null,
      backordered_lines: 0,
      pending_exceptions: 0,
    });
    const all = { create: true, confirm: true, calls: false };
    expect(rowActions(row("confirmed"), all, undefined)).toContain("delivery");
    expect(rowActions(row("draft"), all, undefined)).not.toContain("delivery");
    expect(rowActions(row("dispatched"), all, undefined)).not.toContain("delivery");
    expect(
      rowActions(row("confirmed"), { create: false, confirm: false, calls: true }, undefined),
    ).not.toContain("delivery");
  });
});

describe("event history", () => {
  it("labels the actions, falling back to the raw action", () => {
    expect(eventLabel("sales.order.created")).toBe("Order created");
    expect(eventLabel("sales.order.confirmed")).toBe("Order confirmed");
    expect(eventLabel("sales.order.delivery_changed")).toBe("Delivery changed");
    expect(eventLabel("sales.order.attachment_added")).toBe("File attached");
    expect(eventLabel("inventory.reservation.reserved")).toBe("Stock reserved");
    expect(eventLabel("inventory.reservation.released")).toBe("Reserved stock released");
    expect(eventLabel("inventory.reservation.extended")).toBe("Reservation extended");
    expect(eventLabel("inventory.reservation.consumed")).toBe("Reserved stock picked");
    expect(eventLabel("sales.order.something_new")).toBe("sales.order.something_new");
  });
});

describe("attachments", () => {
  it("takes PDF and images up to 10 MB", () => {
    expect(attachmentProblem({ name: "po.pdf", type: "application/pdf", size: 1000 })).toBeNull();
    expect(attachmentProblem({ name: "photo.JPG", type: "", size: 1000 })).toBeNull();
    expect(attachmentProblem({ name: "a.docx", type: "application/msword", size: 10 })).toMatch(
      /PDF, PNG/,
    );
    expect(attachmentProblem({ name: "big.pdf", type: "application/pdf", size: 11e6 })).toMatch(
      /10 MB/,
    );
    expect(attachmentProblem({ name: "e.png", type: "image/png", size: 0 })).toMatch(/empty/);
  });
});

describe("event history", () => {
  it("names the decision from the order's exceptions, and the actor otherwise", () => {
    const items = eventItems(
      [
        {
          action: "sales.order.confirmed",
          actor_name: "Amina Yusuf",
          occurred_at: "2026-12-15T09:00:00Z",
        },
        {
          action: "sales.order.exception_approved",
          actor_name: "Daniel Ouma",
          reason: "OK: a weekly buyer.",
          occurred_at: "2026-12-15T10:00:00Z",
        },
        { action: "sales.order.unknown", occurred_at: "2026-12-15T11:00:00Z" },
      ],
      [
        {
          kind: "price",
          status: "approved",
          decided_at: "2026-12-15T10:00:01Z",
          decided_by_name: "Daniel Ouma",
        },
      ],
    );
    expect(items.map((i) => i.text)).toEqual([
      "Order confirmed · Amina Yusuf",
      "Price override approved by Daniel Ouma",
      "sales.order.unknown",
    ]);
    expect(items[1]?.detail).toBe("OK: a weekly buyer.");
  });
});
