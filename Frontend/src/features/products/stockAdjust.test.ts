import { describe, expect, it } from "vitest";
import type { Me } from "../../api/client";
import { ApiError } from "../../api/client";
import { personas } from "../../mocks/personas";
import {
  blocker,
  branchesWith,
  canAt,
  composeReason,
  formFieldErrors,
  noteLimit,
  parseQty,
  parseReason,
  pickBranch,
  preview,
  toBase,
  toBody,
  type Balance,
  type Draft,
} from "./stockAdjust";

const balance: Balance = {
  location_id: "loc-1",
  location_code: "MSA.STORE",
  sku_id: "sku-1",
  batch_id: "batch-1",
  batch: { lot_number: "SYN-LOT-1", expires_on: "2028-03-01", expiry_precision: "month" },
  bucket: "available",
  quantity: 90,
  expired: false,
  usable: true,
  reserved: 0,
  available_to_promise: 90,
  last_posting_id: "p",
  updated_at: "2026-11-20T08:00:00Z",
};

const base = { code: "capsule", numerator: 1, denominator: 1 };
const pack = { code: "pack", numerator: 100, denominator: 1 };

function draft(over: Partial<Draft> = {}): Draft {
  return {
    type: "damaged",
    direction: -1,
    skuId: "sku-1",
    balance,
    newLot: { locationId: "", lotNumber: "", expiry: "" },
    qty: 3,
    unit: base,
    note: "",
    ...over,
  };
}

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;

describe("reasons", () => {
  it("writes the type in front of the note, and reads it back", () => {
    expect(composeReason("damaged", "  crushed in bay 4 ")).toBe("Damaged: crushed in bay 4");
    expect(composeReason("lost", "")).toBe("Lost / theft");
    expect(parseReason("Count correction: shelf B").type?.id).toBe("count");
    expect(parseReason("Count correction: shelf B").note).toBe("shelf B");
    expect(parseReason("Expired").type?.id).toBe("expired");
    expect(parseReason("Posted by the old system")).toEqual({
      type: null,
      note: "Posted by the old system",
    });
  });

  it("keeps the whole reason within the API's 500 characters", () => {
    const note = "x".repeat(noteLimit("return"));
    expect(composeReason("return", note)).toHaveLength(500);
  });
});

describe("quantities", () => {
  it("takes whole numbers only", () => {
    expect(parseQty("12")).toBe(12);
    expect(parseQty("0")).toBeNull();
    expect(parseQty("1.5")).toBeNull();
    expect(parseQty("")).toBeNull();
    expect(parseQty("-2")).toBeNull();
  });

  it("converts to base units exactly, or not at all", () => {
    expect(toBase(3, pack)).toBe(300);
    expect(toBase(3, { code: "half", numerator: 1, denominator: 2 })).toBeNull();
    expect(toBase(4, { code: "half", numerator: 1, denominator: 2 })).toBe(2);
  });

  it("previews the batch before and after", () => {
    expect(preview(draft())).toEqual({ before: 90, after: 87 });
    expect(preview(draft({ type: "found" }))).toEqual({ before: 90, after: 93 });
    expect(preview(draft({ type: "count", direction: 1, qty: 1, unit: pack }))).toEqual({
      before: 90,
      after: 190,
    });
    expect(preview(draft({ balance: "new", type: "found" })).before).toBe(0);
  });
});

describe("the request", () => {
  it("sends a signed whole quantity in the entered unit against the batch", () => {
    expect(
      toBody(
        draft({ note: "crushed", unit: pack, qty: 1, balance: { ...balance, quantity: 500 } }),
      ),
    ).toEqual({
      reason: "Damaged: crushed",
      lines: [
        {
          location_id: "loc-1",
          sku_id: "sku-1",
          batch_id: "batch-1",
          bucket: "available",
          quantity: -1,
          unit: "pack",
        },
      ],
    });
  });

  it("names a new lot by lot number and expiry", () => {
    const body = toBody(
      draft({
        type: "found",
        balance: "new",
        newLot: { locationId: "loc-2", lotNumber: " SYN-9 ", expiry: "2027-03" },
      }),
    );
    expect(body.lines[0]).toEqual({
      location_id: "loc-2",
      sku_id: "sku-1",
      lot_number: "SYN-9",
      expiry: "2027-03",
      bucket: "available",
      quantity: 3,
      unit: "capsule",
    });
  });
});

describe("what blocks posting", () => {
  it("explains each missing piece", () => {
    expect(blocker(draft())).toBeNull();
    expect(blocker(draft({ balance: null }))).toMatch(/Choose the batch/);
    expect(blocker(draft({ qty: null }))).toMatch(/whole quantity/);
    expect(blocker(draft({ qty: 91 }))).toMatch(/more than the batch holds/);
    expect(blocker(draft({ type: "found", qty: 91 }))).toBeNull();
    expect(blocker(draft({ balance: "new" }))).toMatch(/recorded batch/);
    expect(blocker(draft({ type: "found", balance: "new" }))).toMatch(/where the stock is/);
    expect(
      blocker(
        draft({
          type: "found",
          balance: "new",
          newLot: { locationId: "l", lotNumber: "SYN", expiry: "March" },
        }),
      ),
    ).toMatch(/expiry/);
    expect(blocker(draft({ unit: { code: "half", numerator: 1, denominator: 2 } }))).toMatch(
      /whole number of base units/,
    );
  });
});

describe("permissions by branch", () => {
  it("checks the permission at the branch, not across all of them", () => {
    const head = meOf("head");
    const mombasa = head.branches[0]!.branch.id;
    expect(canAt(head, mombasa, "inventory.adjust.post")).toBe(true);
    expect(canAt(head, "00000000-0000-4000-8000-0000000000b1", "inventory.adjust.post")).toBe(
      false,
    );
    expect(branchesWith(meOf("director"), "inventory.adjust.post")).toEqual([]);
    expect(branchesWith(meOf("director"), "inventory.stock.read")[0]?.id).toBe(
      meOf("director").working_branch_id,
    );
  });

  it("starts on the branch asked for only when it is allowed", () => {
    const allowed = [{ id: "a" }, { id: "b" }];
    expect(pickBranch(allowed, "b")).toBe("b");
    expect(pickBranch(allowed, "z")).toBe("a");
    expect(pickBranch([], "a")).toBeNull();
  });
});

describe("API errors", () => {
  it("puts field errors on the form field they belong to", () => {
    const e = new ApiError({
      status: 422,
      code: "VALIDATION_FAILED",
      message: "bad",
      fields: [
        { field: "reason", message: "too long" },
        { field: "lines[0].expiry", message: "not a date" },
      ],
    });
    expect(formFieldErrors(e)).toEqual({ note: "too long", expiry: "not a date" });
  });
});
