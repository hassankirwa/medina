import { describe, expect, it } from "vitest";
import type { BatchStock, SkuStockByBranch } from "./stockApi";
import {
  batchRowKey,
  branchStockLabel,
  catalogueSearch,
  daysUntil,
  expiryBand,
  fefoOrder,
  formatDate,
  listFilterFor,
  ordinal,
  pageRange,
  parseWholeUnits,
  pickLabel,
  sellableShare,
  signedQty,
  topUpQuantity,
  productStockStatus,
} from "./stockLabels";

const q = (
  usable: number,
  extra: Partial<BatchStock["quantities"]> = {},
): BatchStock["quantities"] => {
  const reserved = extra.reserved ?? 0;
  return {
    available: usable,
    quarantine: 0,
    damaged: 0,
    expired: 0,
    on_hand: usable,
    usable,
    reserved,
    available_to_promise: Math.max(0, usable - reserved),
    ...extra,
  };
};

function batch(
  lot: string,
  branch: string,
  expires: string,
  usable: number,
  o: Partial<BatchStock> = {},
): BatchStock {
  return {
    batch_id: `b-${lot}`,
    lot_number: lot,
    location_id: `l-${branch}`,
    branch_id: branch,
    expires_on: expires,
    expired: false,
    days_left: 100,
    quantities: q(usable),
    ...o,
  } as BatchStock;
}

describe("FEFO pick order", () => {
  it("ranks sellable batches per branch by expiry and never picks expired or held stock", () => {
    const rows = [
      batch("A", "main", "2027-06-30", 90),
      batch("A", "msa", "2027-06-30", 20),
      batch("B", "main", "2027-11-30", 150),
      batch("OLD", "main", "2026-01-01", 30, { expired: true, days_left: -10 }),
      batch("QA", "main", "2027-01-01", 0, { quantities: q(0, { quarantine: 100, on_hand: 100 }) }),
    ];
    const order = fefoOrder(rows);
    const label = (r: BatchStock) => pickLabel(order.get(batchRowKey(r)));
    expect(rows.map(label)).toEqual([
      "1st · FEFO",
      "1st · FEFO",
      "2nd",
      "Expired · do not pick",
      "Quarantine · not for sale",
    ]);
  });

  it("gives one rank to the same expiry at two locations of a branch", () => {
    const a = batch("A", "main", "2027-06-30", 5);
    const b = { ...batch("A", "main", "2027-06-30", 5), location_id: "other" };
    const c = batch("C", "main", "2027-08-01", 5);
    const order = fefoOrder([a, b, c]);
    expect([a, b, c].map((r) => pickLabel(order.get(batchRowKey(r))))).toEqual([
      "1st · FEFO",
      "1st · FEFO",
      "2nd",
    ]);
  });
});

describe("catalogue URL and API filter", () => {
  it("drops unknown values from the URL", () => {
    expect(
      catalogueSearch({ q: "amox", view: "nope", schedule: "rx", stock: "bad", branch: "" }),
    ).toEqual({
      q: "amox",
      view: undefined,
      category: undefined,
      schedule: "rx",
      stock: undefined,
      branch: undefined,
    });
  });

  it("lets a tab narrow on top of the filters", () => {
    expect(listFilterFor({})).toEqual({ status: "approved" });
    expect(listFilterFor({ view: "low", stock: "in_stock", q: "para" })).toEqual({
      status: "approved",
      q: "para",
      stock_status: "below_reorder",
    });
    expect(listFilterFor({ view: "expiring" })).toEqual({ status: "approved", expiring: true });
    expect(listFilterFor({ view: "rx", schedule: "otc" })).toEqual({
      status: "approved",
      schedule: "rx",
    });
    expect(listFilterFor({ view: "inactive", category: "c1", branch: "b1" })).toEqual({
      status: "inactive",
      category_id: "c1",
      branch_id: "b1",
    });
  });

  it("describes the page shown", () => {
    expect(pageRange(0, 50, 50, 1248)).toBe("Showing 1–50 of 1,248");
    expect(pageRange(2, 50, 8, 108)).toBe("Showing 101–108 of 108");
    expect(pageRange(0, 50, 0, 0)).toBe("Showing 0 of 0");
  });
});

describe("stock words and numbers", () => {
  it("formats signed movement quantities with a true minus", () => {
    expect(signedQty(150)).toBe("+150");
    expect(signedQty(-2000)).toBe("−2,000");
    expect(signedQty(0)).toBe("0");
  });

  it("only accepts whole base units", () => {
    expect(parseWholeUnits(" 1,200 ")).toBe(1200);
    expect(parseWholeUnits("0")).toBe(0);
    expect(parseWholeUnits("1.5")).toBeNull();
    expect(parseWholeUnits("-3")).toBeNull();
    expect(parseWholeUnits("")).toBeNull();
  });

  it("works out the top-up to the maximum when a branch is low", () => {
    const rule = {
      reorder_at: 200,
      max: 600,
      version: 1,
      branch_id: "b",
      sku_id: "s",
      updated_by: "u",
      updated_at: "",
    };
    expect(topUpQuantity({ status: "below_reorder", reorder_rule: rule, quantities: q(150) })).toBe(
      450,
    );
    expect(topUpQuantity({ status: "in_stock", reorder_rule: rule, quantities: q(900) })).toBe(
      null,
    );
    expect(topUpQuantity({ status: "out_of_stock", reorder_rule: null, quantities: q(0) })).toBe(
      null,
    );
    expect(branchStockLabel({ status: "in_stock", reorder_rule: null })).toBe("In stock · no rule");
    expect(branchStockLabel({ status: "in_stock", reorder_rule: rule })).toBe("Healthy");
  });

  it("rates a product as the API does: none sellable is out, any branch at its level is low", () => {
    const rule = (reorder_at: number) => ({
      reorder_at,
      max: reorder_at + 100,
      version: 1,
      branch_id: "b",
      sku_id: "s",
      updated_by: "u",
      updated_at: "",
    });
    const sku = (rows: Array<[number, number | null]>) => ({
      branches: rows.map(([usable, at]) => ({
        quantities: q(usable),
        reorder_rule: at == null ? null : rule(at),
      })) as SkuStockByBranch["branches"],
      total: q(rows.reduce((n, [u]) => n + u, 0)),
    });
    expect(productStockStatus([])).toBeNull();
    expect(productStockStatus([null])).toBeNull();
    // A branch that never stocked it, without a rule, doesn't make it out of stock.
    expect(
      productStockStatus([
        sku([
          [500, null],
          [0, null],
        ]),
      ]),
    ).toBe("in_stock");
    expect(
      productStockStatus([
        sku([
          [500, 100],
          [150, 200],
        ]),
      ]),
    ).toBe("below_reorder");
    expect(productStockStatus([sku([[0, 100]]), sku([[0, null]])])).toBe("out_of_stock");
    // Stock reserved for orders is not available to sell (ADR 0015).
    const held = {
      branches: [{ quantities: q(300, { reserved: 300 }), reorder_rule: null }],
      total: q(300, { reserved: 300 }),
    } as unknown as Pick<SkuStockByBranch, "branches" | "total">;
    expect(productStockStatus([held])).toBe("out_of_stock");
  });

  it("tops up from what is available to sell, not what is on the shelf", () => {
    const rule = {
      reorder_at: 200,
      max: 600,
      version: 1,
      branch_id: "b",
      sku_id: "s",
      updated_by: "u",
      updated_at: "",
    };
    expect(
      topUpQuantity({
        status: "below_reorder",
        reorder_rule: rule,
        quantities: q(500, { reserved: 400 }),
      }),
    ).toBe(500);
  });

  it("bands expiry and formats dates without time-zone drift", () => {
    expect(expiryBand(0)).toBe("expired");
    expect(expiryBand(30)).toBe("within_30");
    expect(expiryBand(31)).toBe("within_90");
    expect(expiryBand(91)).toBe("later");
    expect(daysUntil("2027-01-31", "2027-01-01")).toBe(30);
    expect(formatDate("2027-06-01", "month")).toBe("Jun 2027");
    expect(formatDate("2027-06-30")).toMatch(/30 Jun 2027/);
  });

  it("caps the sellable share between 0 and 100", () => {
    expect(sellableShare(50, 200)).toBe(25);
    expect(sellableShare(0, 0)).toBe(0);
    expect(sellableShare(null, 10)).toBe(0);
  });

  it("writes ordinals", () => {
    expect([1, 2, 3, 4, 11, 12, 13, 21, 22, 112].map(ordinal)).toEqual([
      "1st",
      "2nd",
      "3rd",
      "4th",
      "11th",
      "12th",
      "13th",
      "21st",
      "22nd",
      "112th",
    ]);
  });
});
