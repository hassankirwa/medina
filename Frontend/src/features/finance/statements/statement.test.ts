import { describe, expect, it } from "vitest";
import {
  bandOf,
  defaultPeriod,
  filterRows,
  lineDetails,
  overLimit,
  period,
  whatsAppTo,
  type ReceivablesRow,
} from "./statement";

const row = (over: Partial<ReceivablesRow>): ReceivablesRow => ({
  customer_id: "c",
  customer_code: "CUS-00001",
  customer_name: "Synthetic Chemist",
  status: "active",
  credit_limit: "100.00",
  not_due: "0.00",
  days_1_30: "0.00",
  days_31_60: "0.00",
  days_61_90: "0.00",
  over_90: "0.00",
  unallocated: "0.00",
  balance: "0.00",
  ...over,
});

describe("statement period", () => {
  it("defaults to the first of last month until today", () => {
    expect(defaultPeriod("2026-12-10")).toEqual({ from: "2026-11-01", to: "2026-12-10" });
    expect(defaultPeriod("2027-01-05")).toEqual({ from: "2026-12-01", to: "2027-01-05" });
  });

  it("keeps a typed period and swaps one typed backwards", () => {
    expect(period({ from: "2026-10-01", to: "2026-10-31" }, "2026-12-10")).toEqual({
      from: "2026-10-01",
      to: "2026-10-31",
    });
    expect(period({ from: "2026-12-05", to: "2026-12-01" }, "2026-12-10")).toEqual({
      from: "2026-12-01",
      to: "2026-12-05",
    });
    expect(period({ from: "soon" }, "2026-12-10").from).toBe("2026-11-01");
  });
});

describe("ageing", () => {
  it("puts an invoice in the band of its days past due", () => {
    const at = "2026-12-10";
    expect(bandOf({ date: "2026-12-01", due_date: "2026-12-31" }, at)).toBe("not_due");
    expect(bandOf({ date: "2026-11-01", due_date: "2026-12-10" }, at)).toBe("not_due");
    expect(bandOf({ date: "2026-11-01", due_date: "2026-12-09" }, at)).toBe("days_1_30");
    expect(bandOf({ date: "2026-09-01", due_date: "2026-10-05" }, at)).toBe("days_61_90");
    expect(bandOf({ date: "2026-07-01", due_date: null }, at)).toBe("over_90");
  });

  it("filters over the limit and overdue", () => {
    const rows = [
      row({ customer_id: "a", balance: "150.00", not_due: "150.00" }),
      row({ customer_id: "b", balance: "50.00", days_31_60: "50.00" }),
      row({ customer_id: "c", balance: "500.00", credit_limit: null, not_due: "500.00" }),
    ];
    expect(overLimit(rows[0]!)).toBe(true);
    expect(overLimit(rows[2]!)).toBe(false);
    expect(filterRows(rows, { overLimit: true }).map((r) => r.customer_id)).toEqual(["a"]);
    expect(filterRows(rows, { overdue: true }).map((r) => r.customer_id)).toEqual(["b"]);
    expect(filterRows(rows, {})).toHaveLength(3);
  });
});

describe("sharing", () => {
  it("reads a line as the statement's details column", () => {
    expect(
      lineDetails({ kind: "payment", document: "RCP-2026-00001", detail: "M-Pesa QK7X2ABC9D" }),
    ).toBe("Payment RCP-2026-00001 · M-Pesa QK7X2ABC9D");
    expect(lineDetails({ kind: "invoice", document: "INV-0168", detail: null })).toBe(
      "Invoice INV-0168",
    );
  });

  it("links WhatsApp to a Kenyan number only", () => {
    expect(whatsAppTo("0712 345 678", "Hi")).toBe("https://wa.me/254712345678?text=Hi");
    expect(whatsAppTo("+254 712 345 678", "a b")).toBe("https://wa.me/254712345678?text=a%20b");
    expect(whatsAppTo("12345", "Hi")).toBeNull();
    expect(whatsAppTo(null, "Hi")).toBeNull();
  });
});
