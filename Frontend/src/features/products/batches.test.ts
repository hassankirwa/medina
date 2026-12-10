import { beforeEach, describe, expect, it } from "vitest";
import {
  daysLeft,
  expiryByMonth,
  formatExpiry,
  horizonEnd,
  isBatchView,
  nextStep,
  pickFirst,
  pushRecent,
  readRecent,
  RECENT_KEY,
  RECENT_MAX,
  rowQuantity,
  viewQuery,
  type BatchRow,
} from "./batches";

function row(over: Partial<BatchRow> & { q?: Partial<BatchRow["quantities"]> } = {}): BatchRow {
  const { q, ...rest } = over;
  const quantities = {
    available: 10,
    quarantine: 0,
    damaged: 0,
    expired: 0,
    on_hand: 10,
    usable: 10,
    reserved: 0,
    available_to_promise: 10,
    ...q,
  };
  return {
    batch_id: "b",
    lot_number: "LOT",
    expires_on: "2027-03-01",
    expiry_precision: "day",
    days_left: 60,
    expired: false,
    sku_id: "s",
    stock_code: "SKU-1",
    sku_label: "Sku",
    base_unit: "tablet",
    product_id: "p",
    product_label: "Product",
    branch_id: "br",
    branch_code: "MAIN",
    branch_name: "Main",
    location_id: "l",
    location_code: "MAIN.WH",
    location_name: "Store",
    quantities,
    ...rest,
  };
}

describe("expiry tabs", () => {
  it("map to the API's filters", () => {
    expect(viewQuery("short")).toEqual({ expiry: "short_dated" });
    expect(viewQuery("30")).toEqual({ expiry: "within_30_days" });
    expect(viewQuery("90")).toEqual({ expiry: "within_31_to_90_days" });
    expect(viewQuery("quarantine")).toEqual({ bucket: "quarantine" });
    expect(viewQuery("all")).toEqual({});
    expect(isBatchView("expired")).toBe(true);
    expect(isBatchView("soon")).toBe(false);
  });
});

describe("days left and next step", () => {
  it("reads expiry the way the API judges it", () => {
    expect(daysLeft(row({ days_left: -5, expired: true }))).toEqual({
      label: "Expired 5 d ago",
      tone: "danger",
    });
    expect(daysLeft(row({ days_left: 0, expired: true })).label).toBe("Expired today");
    expect(daysLeft(row({ days_left: 1 }))).toEqual({ label: "1 day", tone: "warning" });
    expect(daysLeft(row({ days_left: 41 })).tone).toBe("info");
    expect(daysLeft(row({ days_left: 200 })).tone).toBe("neutral");
  });

  it("suggests a step without inventing workflows", () => {
    expect(nextStep(row({ days_left: -2, expired: true })).kind).toBe("remove");
    expect(
      nextStep(row({ days_left: -2, expired: true, q: { available: 0, expired: 10 } })).kind,
    ).toBe("advice");
    expect(nextStep(row({ days_left: 41, q: { quarantine: 5 } })).kind).toBe("quarantine");
    expect(nextStep(row({ days_left: 12 })).label).toMatch(/Sell or return/);
    expect(nextStep(row({ days_left: 300 })).kind).toBe("none");
  });

  it("shows the quarantine bucket under the quarantine tab", () => {
    const r = row({ q: { available: 0, quarantine: 7, on_hand: 9 } });
    expect(rowQuantity(r, "quarantine")).toBe(7);
    expect(rowQuantity(r, "all")).toBe(9);
  });
});

describe("expiry chart", () => {
  const today = new Date(Date.UTC(2026, 11, 5));

  it("adds quantity by month of expiry over 12 months from this month", () => {
    const bars = expiryByMonth(
      [
        row({ expires_on: "2026-11-30", days_left: -5, expired: true, q: { on_hand: 99 } }),
        row({ expires_on: "2026-12-31", days_left: 26, q: { on_hand: 120 } }),
        row({ expires_on: "2026-12-20", days_left: 15, q: { on_hand: 40 } }),
        row({ expires_on: "2027-11-01", days_left: 331, q: { on_hand: 5 } }),
        row({ expires_on: "2027-12-01", days_left: 361, q: { on_hand: 1000 } }),
      ],
      today,
    );
    expect(bars).toHaveLength(12);
    expect(bars[0]).toMatchObject({ key: "2026-12", quantity: 160, batches: 2 });
    expect(bars[11]).toMatchObject({ key: "2027-11", quantity: 5 });
    expect(bars.reduce((n, b) => n + b.quantity, 0)).toBe(165);
    expect(horizonEnd(today)).toBe("2027-12-01");
  });

  it("prints month-only expiry as the month", () => {
    expect(formatExpiry("2028-03-01", "month")).toBe("Mar 2028");
    expect(formatExpiry("2028-03-15", "day")).toMatch(/15 Mar 2028/);
  });
});

describe("pick first", () => {
  it("takes the soonest sellable batch, skipping expired and empty ones", () => {
    const a = row({ lot_number: "A", expires_on: "2026-12-01", days_left: -4, expired: true });
    const b = row({ lot_number: "B", expires_on: "2027-01-01", q: { usable: 0 } });
    const c = row({ lot_number: "C", expires_on: "2027-06-01" });
    const d = row({ lot_number: "D", expires_on: "2027-02-01" });
    expect(pickFirst([a, b, c, d])?.lot_number).toBe("D");
    expect(pickFirst([a, b])).toBeNull();
  });
});

describe("recently viewed", () => {
  beforeEach(() => window.sessionStorage.clear());

  it("keeps the newest first, once each, up to the limit", () => {
    for (let i = 0; i < RECENT_MAX + 2; i++)
      pushRecent({ productId: `p${i}`, label: `P${i}`, viewedAt: "2026-12-05T08:00:00Z" });
    pushRecent({ productId: "p5", label: "P5", viewedAt: "2026-12-05T09:00:00Z" });
    const list = readRecent();
    expect(list).toHaveLength(RECENT_MAX);
    expect(list[0]?.productId).toBe("p5");
    expect(list.filter((r) => r.productId === "p5")).toHaveLength(1);
  });

  it("ignores a damaged entry", () => {
    window.sessionStorage.setItem(RECENT_KEY, "{not json");
    expect(readRecent()).toEqual([]);
    window.sessionStorage.setItem(RECENT_KEY, JSON.stringify([{ productId: 1 }]));
    expect(readRecent()).toEqual([]);
  });
});
