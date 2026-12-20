import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import type { SalesOrder } from "./api";
import {
  ALL_CHANNELS,
  apiOrderErrors,
  awaitingPayment,
  backordersSearch,
  CHANNELS,
  commentRequired,
  onlyPayment,
  placeText,
  savedPlace,
  filterBackorders,
  checkOrder,
  confirmOutcome,
  emptyForm,
  hasErrors,
  lineAmount,
  newLine,
  orderBody,
  orderNumber,
  ordersSearch,
  parseQuantity,
  percentChange,
  salesAccess,
  steps,
  sum,
  whatsappText,
  type OrderForm,
} from "./orders";

const me = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  if ("error" in p.me) throw new Error("not provisioned");
  return p.me;
};

const MAIN = "00000000-0000-4000-8000-0000000000b1";
const MOMBASA = "00000000-0000-4000-8000-0000000000b2";

function form(patch: Partial<OrderForm> = {}): OrderForm {
  return {
    ...emptyForm(MAIN),
    customer: { id: "c1", code: "CUS-00118", name: "Coast Care Pharmacy", status: "active" },
    delivery_address: "Moi Avenue, Mombasa",
    ...patch,
  };
}

describe("order words", () => {
  it("numbers orders like the API", () => {
    expect(orderNumber(42)).toBe("SO-00042");
  });

  it("reads list filters from the URL, dropping what it doesn't know", () => {
    expect(
      ordersSearch({
        status: "awaiting_approval",
        channel: "fax",
        mine: "true",
        from: "2026-12-01",
        to: "soon",
      }),
    ).toEqual({
      status: "awaiting_approval",
      channel: undefined,
      branch: undefined,
      customer: undefined,
      mine: true,
      from: "2026-12-01",
      to: undefined,
      backordered: undefined,
      q: undefined,
    });
    expect(ordersSearch({ q: " coast " }).q).toBe("coast");
  });
});

describe("who may do what", () => {
  it("lets telesales write orders at their branches only (BD-27)", () => {
    const a = salesAccess(me("agent"));
    expect(a.read).toBe(true);
    expect(a.createSites.map((s) => s.id).sort()).toEqual([MAIN, MOMBASA].sort());
    expect(a.confirm(MAIN)).toBe(true);
    expect(a.create("00000000-0000-4000-8000-0000000000b3")).toBe(false);
  });

  it("lets the director read orders for credit decisions, but not write them", () => {
    const d = salesAccess(me("director"));
    expect(d.read).toBe(true);
    expect(d.createSites).toEqual([]);
    expect(d.backorders).toBe(false);
  });

  it("keeps the warehouse out", () => {
    expect(salesAccess(me("warehouse")).read).toBe(false);
  });
});

describe("the draft form", () => {
  it("needs a customer, a unit and whole quantities", () => {
    const l = { ...newLine({ id: "s1", label: "Paracetamol" }), quantity: "2.5" };
    const e = checkOrder(form({ customer: null, lines: [l] }), "2026-12-08");
    expect(e.customer).toBeTruthy();
    expect(e.line?.[l.key]).toEqual({
      unit: "Choose the unit.",
      quantity: "Whole units, 1 or more.",
    });
  });

  it("needs a price and a reason for a hand-typed price", () => {
    const l = {
      ...newLine({ id: "s1", label: "P" }),
      unit_code: "box",
      override: true,
      override_price: "0",
    };
    const e = checkOrder(form({ lines: [l] }), "2026-12-08");
    expect(e.line?.[l.key]?.price).toBeTruthy();
    expect(e.line?.[l.key]?.reason).toBeTruthy();
  });

  it("refuses the same unit twice and a delivery date in the past", () => {
    const a = { ...newLine({ id: "s1", label: "P" }), unit_code: "box" };
    const b = { ...newLine({ id: "s1", label: "P" }), unit_code: "box" };
    const e = checkOrder(
      form({ lines: [a, b], requested_delivery_on: "2026-12-01" }),
      "2026-12-08",
    );
    expect(e.line?.[b.key]?.unit).toMatch(/already/);
    expect(e.requested).toBeTruthy();
  });

  it("accepts a complete draft and writes the request", () => {
    const l = {
      ...newLine({ id: "s1", label: "P" }),
      unit_code: "box",
      quantity: "3",
      override: true,
      override_price: "300.00",
      override_reason: " Competitor ",
    };
    const f = form({
      lines: [l],
      source_reference: " WA-02418 ",
      delivery_address: " Main shop, Nyali ",
    });
    expect(hasErrors(checkOrder(f, "2026-12-08"))).toBe(false);
    expect(orderBody(f, 4)).toEqual({
      channel: "phone",
      customer_id: "c1",
      site_id: MAIN,
      fulfilment: "delivery",
      delivery_label: null,
      delivery_address: "Main shop, Nyali",
      requested_delivery_on: null,
      source_reference: "WA-02418",
      source_subject: null,
      customer_po: null,
      received_by: null,
      note: null,
      lines: [
        {
          sku_id: "s1",
          unit_code: "box",
          quantity: 3,
          if_short: "backorder",
          override_price: "300.00",
          override_reason: "Competitor",
        },
      ],
      expected_version: 4,
    });
  });

  it("writes the provenance: subject, PO, received by and the salesperson when chosen", () => {
    const f = form({
      channel: "email",
      source_subject: " Stock order request ",
      customer_po: " PO-2026-084 ",
      received_by: "u2",
      salesperson_id: "u3",
    });
    const body = orderBody(f);
    expect(body).toMatchObject({
      source_subject: "Stock order request",
      customer_po: "PO-2026-084",
      received_by: "u2",
      salesperson_id: "u3",
    });
    expect("salesperson_id" in orderBody(form())).toBe(false);
    expect(checkOrder(form({ customer_po: "x".repeat(101) }), "2026-12-08").provenance).toMatch(
      /Customer PO/,
    );
  });

  it("offers no walk-in channel for a new order, but still reads old ones", () => {
    expect(CHANNELS).not.toContain("walk_in");
    expect(ALL_CHANNELS).toContain("walk_in");
    expect(emptyForm(MAIN).fulfilment).toBe("delivery");
  });

  it("asks where to deliver unless the customer collects", () => {
    expect(checkOrder(form({ delivery_address: "  " }), "2026-12-08").delivery).toMatch(
      /where to deliver/,
    );
    const collect = form({ fulfilment: "collect", delivery_address: "left over" });
    expect(hasErrors(checkOrder(collect, "2026-12-08"))).toBe(false);
    expect(orderBody(collect).delivery_address).toBeNull();
    expect(checkOrder(form({ delivery_address: "x".repeat(301) }), "2026-12-08").delivery).toMatch(
      /300/,
    );
    // No customer yet: the customer is what is asked for first.
    expect(checkOrder({ ...emptyForm(MAIN) }, "2026-12-08").delivery).toBeUndefined();
  });

  it("starts the delivery location from the saved address", () => {
    const a = { address: "Moi Avenue", town: "Mombasa", is_default: false };
    const b = { address: "Nyali road", town: null, is_default: true };
    expect(placeText(a)).toBe("Moi Avenue, Mombasa");
    expect(savedPlace([a, b])).toBe("Nyali road");
    expect(savedPlace([a])).toBe("Moi Avenue, Mombasa");
    expect(savedPlace([])).toBe("");
  });

  it("calls an order held only for payment awaiting payment", () => {
    const exc = (kind: string, status = "pending") => ({ kind, status });
    const order = (status: string, ...e: Array<{ kind: string; status: string }>) =>
      ({ status, exceptions: e }) as unknown as SalesOrder;
    expect(onlyPayment(["payment"])).toBe(true);
    expect(onlyPayment(["payment", "price"])).toBe(false);
    expect(onlyPayment([])).toBe(false);
    expect(awaitingPayment(order("awaiting_approval", exc("payment")))).toBe(true);
    // A price approval decided earlier does not change what is waited for now.
    expect(
      awaitingPayment(order("awaiting_approval", exc("price", "approved"), exc("payment"))),
    ).toBe(true);
    expect(awaitingPayment(order("awaiting_approval", exc("credit"), exc("payment")))).toBe(false);
    expect(awaitingPayment(order("confirmed", exc("payment", "approved")))).toBe(false);
    // Finance gives the payment reference when confirming.
    expect(commentRequired(["payment"], "approve")).toBe(true);
    expect(commentRequired(["price"], "approve")).toBe(false);
  });

  it("puts the API's field errors on the right line", () => {
    const a = newLine({ id: "s1", label: "A" });
    const b = newLine({ id: "s2", label: "B" });
    const e = apiOrderErrors(
      [
        { field: "lines[1].quantity", message: "too many" },
        { field: "lines[0].override_reason", message: "say why" },
        { field: "delivery_label", message: "not an address" },
      ],
      [a, b],
    );
    expect(e.line?.[b.key]?.quantity).toBe("too many");
    expect(e.line?.[a.key]?.reason).toBe("say why");
    expect(e.delivery).toBe("not an address");
  });

  it("reads whole quantities only", () => {
    expect(parseQuantity("12")).toBe(12);
    expect(parseQuantity("0")).toBeNull();
    expect(parseQuantity("1e3")).toBeNull();
  });
});

describe("exact money", () => {
  it("multiplies and adds decimal strings without floating point", () => {
    expect(lineAmount("0.10", 3)).toBe("0.30");
    expect(lineAmount("399.00", 8)).toBe("3192.00");
    expect(sum(["2900.00", "500.00", "3192.00", "2160.00"])).toBe("8752.00");
    expect(lineAmount(null, 2)).toBeNull();
  });

  it("says how far a hand price is from the list", () => {
    expect(percentChange("27.50", "25.00")).toBe("−9.09%");
    expect(percentChange("100.00", "110.00")).toBe("+10.00%");
  });
});

describe("what confirming will do (O3)", () => {
  const order = (preview: Partial<NonNullable<SalesOrder["preview"]>>): SalesOrder =>
    ({
      lines: [
        { line_no: 1, unit_code: "box", if_short: "backorder" },
        { line_no: 2, unit_code: "strip", if_short: "cancel" },
      ],
      preview: {
        lines: [
          { line_no: 1, would_reserve: 5, would_short: 3 },
          { line_no: 2, would_reserve: 20, would_short: 0 },
        ],
        exceptions: [],
        blockers: [],
        total: "0.00",
        today: "2026-12-08",
        customer_status: "active",
        licence_status: "ok",
        ...preview,
      },
    }) as unknown as SalesOrder;

  it("counts what is reserved and what is backordered or cancelled", () => {
    const o = confirmOutcome(order({}))!;
    expect(o.stock).toBe(
      "1 line fully reserved, line 1 partly reserved (5 of 8 box); 3 box backordered.",
    );
    expect(o.approvals).toBeNull();
    expect(o.hold).toMatch(/until the order is picked or cancelled/);
  });

  it("names the approvals and the 4-hour hold", () => {
    const o = confirmOutcome(order({ exceptions: ["price", "credit"] }))!;
    expect(o.approvals).toBe(
      "Needs approval: price override and over credit limit (a sales supervisor or head of branch; the head of the selling branch or the director).",
    );
    expect(o.hold).toMatch(/4 hours/);
  });
});

describe("backorders (O6)", () => {
  const row = (o: Partial<Parameters<typeof filterBackorders>[0][number]>) => ({
    order_reference: "SO-00038",
    customer_name: "Coast Care Pharmacy",
    customer_code: "CUS-00118",
    sku_label: "Metronidazole 400 mg tablets",
    stock_code: "SKU-000102",
    available_units: 0,
    ...o,
  });

  it("reads its filters from the URL", () => {
    expect(backordersSearch({ q: " ", branch: "b1", arrived: "true" })).toEqual({
      q: undefined,
      branch: "b1",
      arrived: true,
    });
  });

  it("finds rows by order, customer or product, and those whose stock arrived", () => {
    const rows = [row({}), row({ sku_label: "Paracetamol 500 mg tablets", available_units: 15 })];
    expect(filterBackorders(rows, { q: "parac" })).toHaveLength(1);
    expect(filterBackorders(rows, { q: "cus-00118" })).toHaveLength(2);
    expect(filterBackorders(rows, { arrived: true })[0]!.available_units).toBe(15);
  });
});

describe("plain documents (BD-58)", () => {
  const order = {
    status: "confirmed",
    reference: "SO-00042",
    customer_name: "Neema Mini Mart",
    fulfilment: "collect",
    site: { id: MAIN, name: "Medina Main Warehouse" },
    total: "120.00",
    vat: "19.20",
    total_with_vat: "139.20",
    lines: [
      {
        line_no: 1,
        sku_label: "Paracetamol 500 mg",
        quantity: 2,
        cancelled_quantity: 0,
        unit_code: "box",
        unit_price: "60.00",
      },
    ],
  } as unknown as SalesOrder;

  it("names the selling site on a branded share text", () => {
    expect(whatsappText(order)).toContain("Collect at Medina Main Warehouse");
  });

  it("quotes the customer the total with VAT, as the invoice will", () => {
    expect(whatsappText(order)).toContain("VAT KES 19.20\nTotal incl. VAT KES 139.20");
  });

  it("leaves Medina out of a plain share text", () => {
    const text = whatsappText(order, true);
    expect(text).not.toMatch(/Medina/);
    expect(text).toContain("Order confirmation SO-00042 · Neema Mini Mart");
    expect(text).toContain("Ready for collection");
  });
});

describe("order steps (O4 tracker)", () => {
  const line = (q: Partial<SalesOrder["lines"][number]>) =>
    ({
      picked_quantity: 0,
      packed_quantity: 0,
      in_transit_quantity: 0,
      delivered_quantity: 0,
      ...q,
    }) as SalesOrder["lines"][number];
  const order = (status: SalesOrder["status"], lines: SalesOrder["lines"]) =>
    ({
      status,
      lines,
      exceptions: [],
      created_at: "2026-12-01T08:00:00Z",
      confirmed_at: "2026-12-01T09:00:00Z",
      approved_at: null,
    }) as unknown as SalesOrder;
  const done = (o: SalesOrder) =>
    steps(o)
      .filter((s) => s.done)
      .map((s) => s.label);

  it("marks the warehouse steps from the status", () => {
    expect(done(order("packed", [line({ packed_quantity: 1 })]))).toEqual([
      "Draft",
      "Confirmed",
      "Picked",
      "Packed",
    ]);
  });

  it("marks a step a line reached even when the order is behind (part on the road)", () => {
    const o = order("picking", [line({ picked_quantity: 2, in_transit_quantity: 1 })]);
    expect(done(o)).toEqual(["Draft", "Confirmed", "Picked", "Packed", "Dispatched"]);
  });

  it("names the last step after a partial delivery", () => {
    const o = order("partly_delivered", [line({ delivered_quantity: 1 })]);
    expect(steps(o).at(-1)).toMatchObject({ label: "Partly delivered", done: true });
  });
});
