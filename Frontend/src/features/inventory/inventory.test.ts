import { describe, expect, it } from "vitest";
import {
  KIND_LABEL,
  KIND_TONE,
  POSTING_KINDS,
  dayLabel,
  isStockStatus,
  movementsSearch,
  offSale,
  sourceLink,
} from "./inventory";

describe("movementsSearch", () => {
  it("keeps known filters and drops the rest", () => {
    expect(
      movementsSearch({
        branch: "b1",
        kind: "adjustment",
        sku: "s1",
        from: "2026-12-01",
        to: "2026-12-15",
        junk: "x",
      }),
    ).toEqual({
      branch: "b1",
      kind: "adjustment",
      sku: "s1",
      from: "2026-12-01",
      to: "2026-12-15",
    });
  });

  it("drops an unknown kind, bad dates and empty strings", () => {
    expect(
      movementsSearch({ kind: "teleport", from: "15/12/2026", to: "2026-13-45", branch: "" }),
    ).toEqual({
      branch: undefined,
      kind: undefined,
      sku: undefined,
      from: undefined,
      to: undefined,
    });
  });

  it("drops an end date before the start", () => {
    expect(movementsSearch({ from: "2026-12-10", to: "2026-12-01" })).toMatchObject({
      from: "2026-12-10",
      to: undefined,
    });
  });
});

describe("offSale", () => {
  it("is on hand less sellable, never negative", () => {
    expect(offSale({ on_hand: 120, usable: 100 })).toBe(20);
    expect(offSale({ on_hand: 5, usable: 9 })).toBe(0);
  });

  it("is unknown without stock figures", () => {
    expect(offSale({ on_hand: null, usable: 4 })).toBeNull();
  });
});

describe("sourceLink", () => {
  it("opens goods receipts and transfers", () => {
    expect(sourceLink("goods_receipt", "r1")).toEqual({
      to: "/procurement/receipts/$receiptId",
      params: { receiptId: "r1" },
    });
    expect(sourceLink("transfer_dispatch", "t1")).toEqual({
      to: "/inventory/transfers/$transferId",
      params: { transferId: "t1" },
    });
  });

  it("has no link where the id is not the document's", () => {
    expect(sourceLink("transfer_resolution", "x")).toBeUndefined();
    expect(sourceLink("stock_adjustment", "x")).toBeUndefined();
  });
});

describe("dayLabel", () => {
  it("names today and yesterday, dates otherwise", () => {
    expect(dayLabel("2026-12-15", "2026-12-15")).toBe("Today");
    expect(dayLabel("2026-12-14", "2026-12-15")).toBe("Yesterday");
    expect(dayLabel("2026-12-31", "2027-01-01")).toBe("Yesterday");
    expect(dayLabel("2026-12-01", "2026-12-15")).toMatch(/1 Dec 2026|Dec 1, 2026/);
  });
});

describe("labels", () => {
  it("label and colour every posting kind", () => {
    for (const k of POSTING_KINDS) {
      expect(KIND_LABEL[k]).toBeTruthy();
      expect(KIND_TONE[k]).toBeTruthy();
    }
  });

  it("knows the stock status filters", () => {
    expect(isStockStatus("below_reorder")).toBe(true);
    expect(isStockStatus("plenty")).toBe(false);
  });
});
