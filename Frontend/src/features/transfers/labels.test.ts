import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import type { Me } from "../../api/client";
import type { Transfer, TransferLine, TransferStock } from "./api";
import {
  internalCharge,
  mainUnitCost,
  markupOf,
  pickProblem,
  receiptProblem,
  shortOf,
  suggestPicks,
  transferActions,
  transferReference,
  transferSteps,
} from "./labels";

const meOf = (id: string) => {
  const p = personas.find((x) => x.id === id)!;
  return p.me as Me;
};
const MAIN = "00000000-0000-4000-8000-0000000000b1";
const MSA = "00000000-0000-4000-8000-0000000000b2";

function line(over: Partial<TransferLine> = {}): TransferLine {
  return {
    line_no: 1,
    sku_id: "sku-1",
    stock_code: "SKU-000101",
    sku_label: "Paracetamol 500 mg",
    unit_code: "box",
    quantity: 40,
    base_quantity: 4000,
    dispatched: 0,
    cost_missing: false,
    picks: [],
    ...over,
  };
}

function transfer(over: Partial<Transfer> = {}): Transfer {
  return {
    id: "t-1",
    number: 2,
    reference: "TR-00002",
    from_branch: { id: MAIN, code: "MAIN", name: "Nairobi HQ" },
    to_branch: { id: MSA, code: "MSA", name: "Mombasa branch" },
    status: "draft",
    costs_visible: false,
    prices_fixed: false,
    lines: [line()],
    open_short: 0,
    resolutions: [],
    available_stock: [],
    receiving_locations: [],
    created_by: "someone-else",
    created_by_name: "Someone",
    created_at: "2026-12-01T08:00:00Z",
    updated_by: "someone-else",
    updated_by_name: "Someone",
    updated_at: "2026-12-01T08:00:00Z",
    version: 1,
    ...over,
  };
}

const stock = (lot: string, expires: string, base: number): TransferStock => ({
  batch_id: lot,
  sku_id: "sku-1",
  lot_number: lot,
  expires_on: expires,
  expiry_precision: "month",
  location_id: "loc",
  location_code: "MAIN.WH",
  base_quantity: base,
  reserved: 0,
});

describe("transfer labels", () => {
  it("numbers transfers TR-00042", () => {
    expect(transferReference(42)).toBe("TR-00042");
  });

  it("tracks the steps and stops a rejected transfer where it was", () => {
    expect(transferSteps({ status: "approved", submitted_at: "x", decided_at: "x" })).toEqual([
      { label: "Draft", state: "done" },
      { label: "Submitted", state: "done" },
      { label: "Approved", state: "current" },
      { label: "Dispatched", state: "todo" },
      { label: "Received", state: "todo" },
    ]);
    expect(
      transferSteps({ status: "rejected", submitted_at: "x", decided_at: "x" }).map((s) => s.state),
    ).toEqual(["done", "done", "stopped"]);
    expect(transferSteps({ status: "received" }).every((s) => s.state === "done")).toBe(true);
  });

  it("lets each side act at its own site, and never the maker decide", () => {
    const head = meOf("head");
    const director = meOf("director");
    const warehouse = meOf("warehouse");
    const draft = transfer({ created_by: head.user_id, updated_by: head.user_id });
    expect(transferActions(draft, head)).toMatchObject({ submit: true, withdraw: true });
    expect(transferActions(draft, director).submit).toBe(false);

    const submitted = transfer({ status: "submitted", submitted_by: head.user_id });
    expect(transferActions(submitted, director)).toMatchObject({
      decide: true,
      decideBlocked: null,
    });
    // The head approves at Mombasa only, not at the main warehouse.
    expect(transferActions(submitted, head).decide).toBe(false);
    const own = transfer({ status: "submitted", submitted_by: director.user_id });
    expect(transferActions(own, director).decideBlocked).toMatch(/someone else/);

    expect(transferActions(transfer({ status: "approved" }), warehouse).dispatch).toBe(true);
    expect(transferActions(transfer({ status: "approved" }), head).dispatch).toBe(false);
    expect(transferActions(transfer({ status: "dispatched" }), head).receive).toBe(true);
    expect(transferActions(transfer({ status: "received", open_short: 2 }), director).resolve).toBe(
      true,
    );
  });

  it("suggests batches soonest expiry first, in whole units", () => {
    const picks = suggestPicks(line(), [
      stock("PCM-2406", "2027-06-01", 3050),
      stock("PCM-2411", "2027-11-01", 3000),
    ]);
    expect(picks.map((p) => [p.lot_number, p.available, p.quantity])).toEqual([
      ["PCM-2406", 30, 30],
      ["PCM-2411", 30, 10],
    ]);
    expect(pickProblem([line()], picks)).toBeNull();
    expect(pickProblem([line()], [{ ...picks[0]!, quantity: 31 }])).toMatch(/only 30 available/);
    expect(
      pickProblem(
        [line({ quantity: 20 })],
        picks.map((p) => ({ ...p, quantity: 15 })),
      ),
    ).toMatch(/more than the 20/);
    expect(
      pickProblem(
        [line()],
        picks.map((p) => ({ ...p, quantity: 0 })),
      ),
    ).toMatch(/at least/);
  });

  it("splits a receipt into received, damaged and short", () => {
    expect(shortOf({ sent: 40, received: 37, damaged: 2 })).toBe(1);
    const a = { line_no: 1, pick_no: 1, sent: 40, received: 37, damaged: 2 };
    expect(receiptProblem([a])).toBeNull();
    expect(receiptProblem([{ ...a, received: 40 }])).toMatch(/only 40 were sent/);
    expect(receiptProblem([{ ...a, received: 0, damaged: 0 }])).toMatch(/Nothing arrived/);
  });

  it("works out the internal charge and markup exactly", () => {
    const l = line({ average_cost: "2.480000", transfer_unit_cost: "2.529600" });
    expect(mainUnitCost(l)).toBe("248.000000");
    const t = transfer({
      lines: [l],
      total_value: "10118.40",
      total_cost_value: "9920.00",
    });
    expect(internalCharge(t)).toBe("198.40");
    expect(markupOf(t)).toBe("2");
    expect(markupOf({ ...t, transfer_markup: "2.5" })).toBe("2.5");
  });
});
