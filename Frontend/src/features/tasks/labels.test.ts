import { describe, expect, it } from "vitest";
import {
  age,
  branchChoices,
  documentDetail,
  documentLabel,
  isTaskType,
  stakeText,
  stakeWarns,
  taskLink,
  type Task,
} from "./labels";

const task = (over: Partial<Task>): Task => ({
  key: "x",
  type: "price_change",
  document_id: "doc-1",
  number: 64,
  title: "Organization price list",
  collection: null,
  agreement_id: null,
  agreement_new: false,
  line_no: null,
  requested_by: "Hassan Kirwa",
  requested_at: "2026-12-06T08:00:00Z",
  branch: null,
  stake: [],
  self_created: false,
  decision: null,
  decided_at: null,
  ...over,
});

describe("documentLabel", () => {
  it("names each document as the design does", () => {
    expect(documentLabel(task({}))).toBe("PCR-00064");
    expect(documentLabel(task({ type: "price_agreement", number: 3 }))).toBe("AG-0003 amendment");
    expect(documentLabel(task({ type: "price_agreement", number: 3, agreement_new: true }))).toBe(
      "AG-0003 new",
    );
    expect(documentLabel(task({ type: "credit_limit", title: "CUS-00118 Coast Care" }))).toBe(
      "CUS-00118 Coast Care",
    );
    expect(documentLabel(task({ type: "transfer", number: 14 }))).toBe("TR-00014");
    expect(documentLabel(task({ type: "purchase_order", number: 322 }))).toBe("PO-00322");
    expect(documentLabel(task({ type: "quality_release", number: 5, line_no: 2 }))).toBe(
      "GRN-00005 line 2",
    );
    expect(documentLabel(task({ type: "catalogue", number: null, title: "Synthamol" }))).toBe(
      "Synthamol",
    );
    expect(
      documentLabel(task({ type: "supplier_bill", title: "Sample Supplies, invoice SS-1197" })),
    ).toBe("Sample Supplies, invoice SS-1197");
    expect(documentLabel(task({ type: "payment_run", number: 3, title: "PR-2026-00003" }))).toBe(
      "PR-2026-00003",
    );
  });

  it("adds the request number under a credit limit", () => {
    expect(documentDetail(task({ type: "credit_limit", number: 5 }))).toBe("CLR-00005");
    expect(documentDetail(task({ type: "transfer" }))).toBeNull();
  });
});

describe("stakeText", () => {
  it("words the parts and joins them", () => {
    expect(
      stakeText(
        task({
          stake: [
            { kind: "lines", count: 3 },
            { kind: "below_minimum", count: 1 },
          ],
        }),
      ),
    ).toBe("3 lines · 1 below minimum");
    expect(
      stakeText(task({ stake: [{ kind: "limit_change", from: "100000.00", to: "130000.00" }] })),
    ).toBe("KES 100,000.00 → 130,000.00");
    expect(stakeText(task({ stake: [{ kind: "limit_change", from: null, to: "50000" }] }))).toBe(
      "No limit → 50,000.00",
    );
    expect(
      stakeText(
        task({
          stake: [
            { kind: "total", amount: "412600.00" },
            { kind: "party", name: "GSK Kenya" },
          ],
        }),
      ),
    ).toBe("KES 412,600.00 · GSK Kenya");
    expect(
      stakeText(
        task({
          stake: [
            { kind: "quantity", quantity: 120, unit: "box" },
            { kind: "batch", lot: "MET-2409" },
          ],
        }),
      ),
    ).toBe("120 box in quarantine · batch MET-2409");
    expect(stakeText(task({ stake: [{ kind: "lines", count: 1 }] }))).toBe("1 line");
    expect(stakeText(task({ stake: [] }))).toBe("—");
  });

  it("warns on prices under the minimum only", () => {
    expect(stakeWarns(task({ stake: [{ kind: "below_minimum", count: 1 }] }))).toBe(true);
    expect(stakeWarns(task({ stake: [{ kind: "lines", count: 1 }] }))).toBe(false);
  });
});

describe("age", () => {
  const now = new Date("2026-12-07T12:00:00Z");
  it("reads minutes, hours and days", () => {
    expect(age("2026-12-07T11:42:00Z", now)).toBe("18 min");
    expect(age("2026-12-07T11:59:50Z", now)).toBe("1 min");
    expect(age("2026-12-07T09:00:00Z", now)).toBe("3 h");
    expect(age("2026-12-06T08:00:00Z", now)).toBe("1 d");
    expect(age("2026-12-08T08:00:00Z", now)).toBe("1 min");
  });
});

describe("taskLink", () => {
  it("opens the page that decides each task", () => {
    expect(taskLink(task({}))).toEqual({
      to: "/products/price-changes/$priceChangeId",
      params: { priceChangeId: "doc-1" },
    });
    expect(taskLink(task({ type: "price_agreement", agreement_id: "ag-1" }))).toEqual({
      to: "/customers/agreements/$agreementId",
      params: { agreementId: "ag-1" },
    });
    expect(taskLink(task({ type: "credit_limit" })).to).toBe(
      "/customers/credit/requests/$requestId",
    );
    expect(taskLink(task({ type: "transfer" })).to).toBe("/inventory/transfers/$transferId");
    expect(taskLink(task({ type: "purchase_order" })).to).toBe("/procurement/orders/$orderId");
    expect(taskLink(task({ type: "catalogue", collection: "uoms" }))).toEqual({
      to: "/products/catalogue/$collection/$recordId",
      params: { collection: "uoms", recordId: "doc-1" },
    });
    expect(taskLink(task({ type: "quality_release" }))).toEqual({ to: "/procurement/quarantine" });
    expect(taskLink(task({ type: "sales_order" }))).toEqual({
      to: "/sales/orders/$orderId/approval",
      params: { orderId: "doc-1" },
    });
    expect(taskLink(task({ type: "supplier_bill" }))).toEqual({
      to: "/finance/bills/$billId",
      params: { billId: "doc-1" },
    });
    expect(taskLink(task({ type: "payment_run" }))).toEqual({
      to: "/finance/payment-runs/$runId",
      params: { runId: "doc-1" },
    });
    expect(taskLink(task({ type: "manual_adjustment" }))).toEqual({
      to: "/finance/adjustments/$adjustmentId",
      params: { adjustmentId: "doc-1" },
    });
  });
});

describe("filters", () => {
  it("knows the task types", () => {
    expect(isTaskType("credit_limit")).toBe(true);
    expect(isTaskType("sales_order")).toBe(true);
    expect(isTaskType("invoice")).toBe(false);
  });

  it("offers only branches that have tasks, in the caller's order", () => {
    const tasks = [
      task({ branch: { id: "b2", name: "Mombasa" } }),
      task({ branch: { id: "b1", name: "Nairobi HQ" } }),
      task({ branch: null }),
      task({ branch: { id: "b9", name: "Elsewhere" } }),
    ];
    const mine = [
      { id: "b1", name: "Nairobi HQ" },
      { id: "b2", name: "Mombasa" },
      { id: "b3", name: "Kisumu" },
    ];
    expect(branchChoices(tasks, mine).map((b) => b.id)).toEqual(["b1", "b2", "b9"]);
  });
});
