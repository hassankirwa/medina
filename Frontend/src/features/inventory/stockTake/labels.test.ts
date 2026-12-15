import { describe, expect, it } from "vitest";
import { personas } from "../../../mocks/personas";
import type { Me } from "../../../api/client";
import type { CountLine, StockCount } from "./api";
import {
  SELF_REVIEW,
  approveBody,
  countActions,
  enteredText,
  linesForLot,
  missingReasons,
  parseCount,
  progress,
  reasonErrors,
  recountedBySame,
  reviewLines,
  reviewTotals,
  sameCounter,
  scopeText,
  sheetLines,
  signedQty,
  startSites,
} from "./labels";

const me = (id: string) => personas.find((p) => p.id === id)!.me as Me;
const MAIN = "00000000-0000-4000-8000-0000000000b1";
const PETER = me("warehouse").user_id;

function line(o: Partial<CountLine> = {}): CountLine {
  return {
    id: `l${o.line_no ?? 1}`,
    line_no: 1,
    location_id: "loc",
    location_code: "MAIN.WH",
    sku_id: "sku",
    stock_code: "SKU-000001",
    sku_label: "Amoxicillin",
    base_unit: "capsule",
    batch_id: "b1",
    lot_number: "SYN-LOT-1",
    expires_on: "2028-03-01",
    bucket: "available",
    on_sheet: true,
    round: 1,
    history: [],
    version: 1,
    ...o,
  };
}

function count(o: Partial<StockCount> = {}): StockCount {
  return {
    id: "c1",
    number: 1,
    reference: "SC-MAIN-000001",
    branch_id: MAIN,
    branch_code: "MAIN",
    branch_name: "Nairobi HQ",
    status: "counting",
    all_locations: false,
    all_skus: true,
    blind: false,
    freeze: true,
    frozen: true,
    created_by: "x",
    created_by_name: "X",
    created_at: "2026-12-15T08:00:00Z",
    counter_ids: [],
    posting_ids: [],
    line_count: 0,
    counted_count: 0,
    locations: [],
    skus: [],
    lines: [],
    version: 1,
    ...o,
  };
}

describe("who may do what", () => {
  it("lets a counter count and submit, never review", () => {
    const can = countActions(count({ blind: true }), me("warehouse"));
    expect(can).toMatchObject({ count: true, submit: true, decide: false, cancel: false });
  });

  it("lets a reviewer who took no part decide a submitted count", () => {
    const can = countActions(count({ status: "submitted" }), me("headmain"));
    expect(can).toMatchObject({
      review: true,
      decide: true,
      reviewBlocked: null,
      liftFreeze: true,
    });
  });

  it("blocks a reviewer who counted a line or submitted it, with the reason", () => {
    const head = me("headmain");
    const counted = countActions(count({ status: "submitted", counter_ids: [head.user_id] }), head);
    expect(counted.reviewBlocked).toBe(SELF_REVIEW);
    const submitted = countActions(
      count({ status: "submitted", submitted_by: head.user_id }),
      head,
    );
    expect(submitted.reviewBlocked).toBe(SELF_REVIEW);
  });

  it("offers nothing on a posted count", () => {
    const can = countActions(count({ status: "posted", frozen: false }), me("director"));
    expect(Object.values(can).filter(Boolean)).toEqual([]);
  });

  it("starts counts where the person counts or reviews", () => {
    expect(startSites(me("warehouse")).map((b) => b.code)).toEqual(["MAIN"]);
    expect(startSites(me("director"))).toHaveLength(3);
    expect(startSites(me("finance"))).toEqual([]);
  });
});

describe("the sheet", () => {
  const lines = [
    line({ id: "a", line_no: 2, counted_base: 5 }),
    line({ id: "b", line_no: 1 }),
    line({ id: "c", line_no: 3, lot_number: "syn lot 1", location_code: "MAIN.A1" }),
  ];

  it("filters and keeps sheet order", () => {
    expect(sheetLines(lines, "all").map((l) => l.id)).toEqual(["b", "a", "c"]);
    expect(sheetLines(lines, "uncounted").map((l) => l.id)).toEqual(["b", "c"]);
    expect(sheetLines(lines, "counted").map((l) => l.id)).toEqual(["a"]);
  });

  it("finds a scanned lot whatever its case and spaces, uncounted first", () => {
    expect(linesForLot(lines, " syn-lot-1 ").map((l) => l.id)).toEqual(["b", "a"]);
    expect(linesForLot(lines, "SYNLOT1").map((l) => l.id)).toEqual(["c"]);
    expect(linesForLot(lines, "NOPE")).toEqual([]);
    expect(linesForLot(lines, "  ")).toEqual([]);
  });

  it("reads whole counts only", () => {
    expect(parseCount("0")).toBe(0);
    expect(parseCount(" 24 ")).toBe(24);
    expect(parseCount("")).toBeNull();
    expect(parseCount("2.5")).toBeNull();
    expect(parseCount("-1")).toBeNull();
  });

  it("says what was counted in the unit used", () => {
    expect(enteredText(line())).toBe("Not counted yet");
    expect(enteredText(line({ counted_base: 0 }))).toBe("None found");
    expect(
      enteredText(line({ counted_base: 200, entered_quantity: 2, entered_unit: "pack" })),
    ).toBe("2 pack (200 capsule)");
    expect(
      enteredText(line({ counted_base: 7, entered_quantity: 7, entered_unit: "capsule" })),
    ).toBe("7 capsule");
  });

  it("warns a counter recounting their own line", () => {
    expect(sameCounter(line({ round: 2, previous_counter_id: PETER }), PETER)).toBe(true);
    expect(sameCounter(line({ round: 2, previous_counter_id: "other" }), PETER)).toBe(false);
    expect(sameCounter(line({ round: 1, previous_counter_id: PETER }), PETER)).toBe(false);
    expect(recountedBySame(line({ round: 2, counted_by: PETER, previous_counter_id: PETER }))).toBe(
      true,
    );
  });

  it("shows progress and scope in words", () => {
    expect(progress({ counted_count: 1, line_count: 3 })).toBe(33);
    expect(progress({ counted_count: 0, line_count: 0 })).toBe(0);
    expect(scopeText({ all_locations: true, all_skus: true, location_count: 3 })).toBe(
      "Whole branch",
    );
    expect(scopeText({ all_locations: false, all_skus: false, location_count: 2 })).toBe(
      "2 locations · chosen products",
    );
  });
});

describe("the review", () => {
  const lines = [
    line({ id: "a", line_no: 1, variance: 0, value: "0.00" }),
    line({ id: "b", line_no: 2, variance: -12, value: "-50.40", moved_since_counted: true }),
    line({ id: "c", line_no: 3, variance: 24, value: "100.80" }),
    line({ id: "d", line_no: 4, variance: -650, value: "-552.50", reserved_shortfall: 50 }),
  ];

  it("puts the largest differences first and filters", () => {
    expect(reviewLines(lines, "all").map((l) => l.id)).toEqual(["d", "c", "b", "a"]);
    expect(reviewLines(lines, "variance").map((l) => l.id)).toEqual(["d", "c", "b"]);
    expect(reviewLines(lines, "moved").map((l) => l.id)).toEqual(["b"]);
    expect(reviewLines(lines, "reserved").map((l) => l.id)).toEqual(["d"]);
  });

  it("totals the differences exactly", () => {
    expect(reviewTotals(lines)).toEqual({
      variances: 3,
      moved: 1,
      reserved: 1,
      over: 24,
      short: 662,
      value: "-502.10",
    });
    expect(reviewTotals([line({ variance: 2 })]).value).toBeNull();
  });

  it("needs a reason for every difference, shared or per line", () => {
    expect(missingReasons(lines, "", {}).map((l) => l.id)).toEqual(["b", "c", "d"]);
    expect(missingReasons(lines, "Miscount", {})).toEqual([]);
    expect(missingReasons(lines, "", { b: "x", c: "y", d: " " }).map((l) => l.id)).toEqual(["d"]);
    expect(approveBody(lines, " Miscount ", { b: "Broken", a: "ignored", c: "" })).toEqual({
      reason: "Miscount",
      lines: [{ line_id: "b", reason: "Broken" }],
    });
  });

  it("reads the API's per-line reason errors", () => {
    expect(
      reasonErrors([
        { field: "lines.3.reason", message: "give a reason" },
        { field: "reason", message: "x" },
      ]),
    ).toEqual({ 3: "give a reason" });
  });

  it("signs differences", () => {
    expect(signedQty(3)).toBe("+3");
    expect(signedQty(-1200)).toBe("−1,200");
    expect(signedQty(0)).toBe("0");
  });
});
