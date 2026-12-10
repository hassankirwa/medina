import { describe, expect, it } from "vitest";
import type { Me } from "../../../api/client";
import {
  allocationsOf,
  checkAllocation,
  counterBranch,
  minus,
  normalizeAmount,
  oldestFirst,
  overdueLabel,
  paymentAccess,
  plus,
  previewLines,
} from "./payments";
import type { OpenInvoice, Payment } from "./paymentsApi";
import { receiptText, whatsAppLink } from "./receipt";

const invoice = (document: string, balance: string, due: string): OpenInvoice => ({
  line_id: `line-${document}`,
  entry_id: `entry-${document}`,
  document,
  date: "2026-11-01",
  due_date: due,
  amount: balance,
  balance_due: balance,
});

const open = [
  invoice("INV-0168", "12400.00", "2026-10-27"),
  invoice("INV-0197", "11400.00", "2026-12-21"),
  invoice("INV-0205", "26000.00", "2026-12-25"),
];

describe("money in whole cents", () => {
  it("adds and subtracts without floats", () => {
    expect(plus("0.10", "0.20")).toBe("0.30");
    expect(plus("12,400.00", "7900.6")).toBe("20300.60");
    expect(minus("102700.60", "30000.00")).toBe("72700.60");
    expect(minus("5.00", "7.50")).toBe("-2.50");
  });

  it("reads what people type", () => {
    expect(normalizeAmount("30,000")).toBe("30000.00");
    expect(normalizeAmount("7900.6")).toBe("7900.60");
    expect(normalizeAmount("12.345")).toBeNull();
    expect(normalizeAmount("abc")).toBeNull();
  });
});

describe("oldestFirst", () => {
  it("pays each invoice in full until the money runs out", () => {
    expect(oldestFirst("30000.00", open)).toEqual({
      "line-INV-0168": "12400.00",
      "line-INV-0197": "11400.00",
      "line-INV-0205": "6200.00",
    });
  });

  it("gives nothing to later invoices once the money is used", () => {
    expect(oldestFirst("5000.00", open)).toEqual({
      "line-INV-0168": "5000.00",
      "line-INV-0197": "0.00",
      "line-INV-0205": "0.00",
    });
  });
});

describe("checkAllocation", () => {
  it("leaves the rest on account", () => {
    const c = checkAllocation("60000.00", open, oldestFirst("60000.00", open));
    expect(c).toMatchObject({ allocated: "49800.00", onAccount: "10200.00", over: false });
  });

  it("refuses more than an invoice owes and more than the payment", () => {
    const c = checkAllocation("10000.00", open, {
      "line-INV-0168": "12500.00",
      "line-INV-0197": "abc",
    });
    expect(c.errors["line-INV-0168"]).toMatch(/More than INV-0168 owes/);
    expect(c.errors["line-INV-0197"]).toMatch(/Type an amount/);
    expect(c.over).toBe(true);
  });

  it("sends only invoices given something, as 0.00 text", () => {
    expect(
      allocationsOf(open, { "line-INV-0168": "1,000", "line-INV-0197": "0", "line-INV-0205": "" }),
    ).toEqual([{ line_id: "line-INV-0168", amount: "1000.00" }]);
  });
});

describe("overdueLabel", () => {
  it("counts whole days past due", () => {
    expect(overdueLabel("2026-10-27", "2026-12-10")).toBe("44 d overdue");
    expect(overdueLabel("2026-12-21", "2026-12-10")).toBeNull();
    expect(overdueLabel(null, "2026-12-10")).toBeNull();
  });
});

describe("previewLines", () => {
  const accounts = [
    { id: "a", code: "1010", name: "M-Pesa", kind: "mpesa", branch_id: null, active: true },
    { id: "b", code: "1020", name: "Bank: KCB", kind: "bank", branch_id: null, active: true },
    {
      id: "c",
      code: "1100",
      name: "Receivables control",
      kind: "receivable",
      branch_id: null,
      active: true,
    },
    {
      id: "d",
      code: "1150",
      name: "VAT withheld by customers",
      kind: "tax",
      branch_id: null,
      active: true,
    },
  ];

  it("balances the money and the certificate against the receivable", () => {
    const lines = previewLines({
      accounts,
      method: "bank_transfer",
      branchId: null,
      customer: "Uhuru Clinic",
      amount: "11400.00",
      withholding: { number: "WHT-0007", amount: "200.00" },
      matchedTo: 1,
    });
    expect(lines.map((l) => [l.account, l.debit, l.credit])).toEqual([
      ["1020 Bank: KCB", "11400.00", null],
      ["1150 VAT withheld by customers", "200.00", null],
      ["1100 Receivables control", null, "11600.00"],
    ]);
    expect(lines[2]!.note).toBe("matched to 1 invoice");
  });
});

const me = (perms: Array<[string, string[]]>, org: string[] = [], working: string | null = null) =>
  ({
    organization_permissions: org,
    all_branches: false,
    working_branch_id: working,
    branches: perms.map(([id, permissions]) => ({
      branch: { id, name: id, active: true },
      permissions,
    })),
  }) as unknown as Me;

describe("paymentAccess", () => {
  it("lets finance manage and the counter take payments at its branches", () => {
    expect(paymentAccess(me([], ["finance.manage"]))).toMatchObject({ read: true, manage: true });
    const head = me([
      ["msa", ["finance.counter"]],
      ["ksm", ["customers.read"]],
    ]);
    expect(paymentAccess(head)).toEqual({ read: false, manage: false, counterBranches: ["msa"] });
    expect(counterBranch(head, paymentAccess(head))).toBe("msa");
  });

  it("asks which counter when there are several and none is the working branch", () => {
    const two = me([
      ["msa", ["finance.counter"]],
      ["ksm", ["finance.counter"]],
    ]);
    expect(counterBranch(two, paymentAccess(two))).toBeNull();
    const working = me(
      [
        ["msa", ["finance.counter"]],
        ["ksm", ["finance.counter"]],
      ],
      [],
      "ksm",
    );
    expect(counterBranch(working, paymentAccess(working))).toBe("ksm");
  });
});

describe("receipt", () => {
  const p = {
    code: "RCP-2026-00892",
    branch_name: "Mombasa branch",
    recorded_at: "2026-12-11T07:14:00Z",
    customer_name: "Coast Care Pharmacy",
    customer_code: "CUS-00118",
    paid_by: "Juma Bakari",
    method: "cash",
    reference: null,
    cheque_bank: null,
    amount: "5000.00",
    recorded_by_name: "Brian Ouma",
    status: "allocated",
  } as unknown as Payment;

  it("reads like the printed slip, in Nairobi time, without accounting", () => {
    const t = receiptText(p, "Medina Remedies");
    expect(t).toContain("Payment receipt RCP-2026-00892");
    expect(t).toContain("11 Dec 2026, 10:14");
    expect(t).toContain("Amount: KES 5,000.00");
    expect(t).not.toMatch(/1100|Receivables/);
    expect(whatsAppLink(p, "Medina Remedies")).toMatch(/^https:\/\/wa\.me\/\?text=/);
  });
});
