import { describe, expect, it } from "vitest";
import {
  isStoreShelf,
  shipmentLines,
  siteToday,
  boardSearch,
  dispatchSearch,
  orderReference,
  pickSite,
  runReference,
  toPick,
} from "./warehouse";
import type { PickLine, WarehouseLine } from "./api";

describe("warehouse URL filters", () => {
  it("keeps a valid date and drops anything else", () => {
    expect(boardSearch({ site: " b1 ", date: "2026-12-10" })).toEqual({
      site: "b1",
      date: "2026-12-10",
    });
    expect(boardSearch({ date: "tomorrow" })).toEqual({ site: undefined, date: undefined });
  });

  it("keeps only the run statuses", () => {
    expect(dispatchSearch({ status: "dispatched" }).status).toBe("dispatched");
    expect(dispatchSearch({ status: "lost" }).status).toBeUndefined();
  });

  it("works on the site in the URL only when the user works there", () => {
    const sites = [
      { id: "a", name: "A" },
      { id: "b", name: "B" },
    ];
    expect(pickSite(sites, "b")?.id).toBe("b");
    expect(pickSite(sites, "z")?.id).toBe("a");
    expect(pickSite([], "a")).toBeUndefined();
  });
});

describe("warehouse sums and references", () => {
  it("counts what is left to pick on a line", () => {
    const l = { quantity: 5, picked_quantity: 2, short_quantity: 1 } as PickLine;
    expect(toPick(l)).toBe(2);
  });

  it("pads document numbers", () => {
    expect(runReference(7)).toBe("DR-00007");
    expect(orderReference(31)).toBe("SO-00031");
  });
});

describe("review fixes", () => {
  const batch = (
    id: string,
    q: Partial<Record<"packed" | "in_transit" | "delivered", number>>,
  ) => ({
    batch_id: id,
    lot_number: `LOT-${id}`,
    expires_on: "2027-06-30",
    location_code: "MAIN.A1",
    location_id: `loc-${id}`,
    staged: 0,
    packed: 0,
    in_transit: 0,
    delivered: 0,
    ...q,
  });
  const line = (over: Partial<WarehouseLine>): WarehouseLine =>
    ({
      line_no: 1,
      sku_id: "s",
      sku_label: "Synthaprofen 200 mg",
      stock_code: "SYN-1",
      unit_code: "box",
      per_unit: 100,
      quantity: 10,
      reserved: 0,
      staged: 0,
      packed: 0,
      in_transit: 0,
      delivered: 0,
      cancelled: 0,
      backordered: 0,
      batches: [],
      ...over,
    }) as WarehouseLine;

  it("prints only this shipment, not what was delivered before", () => {
    const l = line({
      delivered: 6,
      in_transit: 4,
      batches: [batch("old", { delivered: 6 }), batch("new", { in_transit: 4 })],
    });
    const [n] = shipmentLines([l]);
    expect(n!.quantity).toBe(4);
    expect(n!.batches.map((b) => b.batch_id)).toEqual(["new"]);
  });

  it("merges a batch picked from two shelves and reprints a finished delivery", () => {
    const two = line({
      packed: 3,
      batches: [
        batch("b1", { packed: 1 }),
        { ...batch("b1", { packed: 2 }), location_id: "loc-other", location_code: "MAIN.B2" },
      ],
    });
    expect(shipmentLines([two])[0]!.batches).toHaveLength(1);
    const done = line({ delivered: 5, batches: [batch("b2", { delivered: 5 })] });
    expect(shipmentLines([done])[0]!.quantity).toBe(5);
  });

  it("gives the site's date, not UTC", () => {
    // 22:30 UTC on 31 Dec is already 1 Jan in Nairobi (UTC+3).
    expect(siteToday("Africa/Nairobi", new Date("2026-12-31T22:30:00Z"))).toBe("2027-01-01");
  });

  it("never takes a scanned lot from staging or transit", () => {
    expect(isStoreShelf("MAIN.A1")).toBe(true);
    expect(isStoreShelf("MAIN.DISPATCH")).toBe(false);
    expect(isStoreShelf("main.transit")).toBe(false);
  });
});
