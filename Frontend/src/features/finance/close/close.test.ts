import { describe, expect, it } from "vitest";
import type { Me } from "../../../api/client";
import { personas } from "../../../mocks/personas";
import {
  adjustmentBody,
  adjustmentSteps,
  blockers,
  byJournal,
  canSend,
  closeAccess,
  emptyLine,
  lineProblem,
  linesFromStatement,
  notBalanced,
  periodSteps,
  totals,
  type Adjustment,
  type DraftLine,
  type PeriodView,
  type SummaryLine,
} from "./close";

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
const finance = meOf("finance");
const director = meOf("director");
const auditor = meOf("auditor");

function view(
  status: PeriodView["period"]["status"],
  requestedBy: string | null = null,
): PeriodView {
  return {
    period: {
      month: "2026-11",
      status,
      requested_by: requestedBy,
      requested_by_name: null,
      requested_at: null,
      changed_by_name: null,
      changed_at: null,
      events: [],
      version: 1,
    },
    figures: {
      entries: 3,
      debits: "10.00",
      credits: "10.00",
      statement_lines_open: 0,
      bills_not_posted: 0,
      runs_not_paid: 0,
      adjustments_not_posted: 0,
      transfers_in_transit: 0,
      deliveries_not_invoiced: 0,
      deliveries_waiting_for_order: 0,
      credit_notes_not_posted: 0,
      branch_days_open: 0,
      items_unexplained: 0,
      statement_balances_open: 0,
      earlier_open: null,
      later_closed: null,
    },
    checks: [
      { key: "month_ended", label: "The month has ended", ok: true, blocking: true, detail: null },
      { key: "no_drafts", label: "No drafts", ok: false, blocking: true, detail: "1 not posted" },
      { key: "stock_valuation", label: "Stock", ok: false, blocking: false, detail: null },
    ],
  };
}

describe("periods", () => {
  it("knows who may do what", () => {
    expect(closeAccess(finance)).toEqual({ read: true, manage: true, approve: false });
    expect(closeAccess(director)).toEqual({ read: true, manage: false, approve: true });
    expect(closeAccess(auditor)).toEqual({ read: true, manage: false, approve: false });
  });

  it("offers finance the request and the director the decision", () => {
    expect(periodSteps(view("open"), closeAccess(finance), finance)).toEqual(["request-close"]);
    expect(periodSteps(view("open"), closeAccess(director), director)).toEqual([]);
    expect(periodSteps(view("closing", finance.user_id), closeAccess(director), director)).toEqual([
      "close",
      "send-back",
    ]);
    expect(periodSteps(view("closed"), closeAccess(director), director)).toEqual(["reopen"]);
    expect(periodSteps(view("closed"), closeAccess(auditor), auditor)).toEqual([]);
  });

  it("never lets the one who asked close the month", () => {
    expect(periodSteps(view("closing", director.user_id), closeAccess(director), director)).toEqual(
      ["send-back"],
    );
  });

  it("lists only the failing blocking checks", () => {
    expect(blockers(view("open").checks).map((c) => c.key)).toEqual(["no_drafts"]);
  });
});

const line = (over: Partial<DraftLine>): DraftLine => ({ ...emptyLine(), ...over });
const kinds: Record<string, string> = { a6100: "expense", a1100: "receivable", a2100: "payable" };
const kindOf = (id: string) => kinds[id];

describe("manual adjustment lines", () => {
  it("shows a live difference and the STf message", () => {
    const t = totals([line({ debit: "500" }), line({ credit: "400.00" }), line({ debit: "abc" })]);
    expect(t).toEqual({ debits: "500.00", credits: "400.00", difference: "100.00" });
    expect(notBalanced(t)).toBe("Not balanced: debits KES 500.00, credits KES 400.00");
    expect(totals([line({ debit: "1,250.5" }), line({ credit: "1250.50" })]).difference).toBe(
      "0.00",
    );
  });

  it("says what a line is missing", () => {
    expect(lineProblem(line({}), undefined)).toBe("Choose an account");
    expect(lineProblem(line({ account_id: "a6100" }), "expense")).toBe("Enter a debit or a credit");
    expect(lineProblem(line({ account_id: "a6100", debit: "1", credit: "1" }), "expense")).toBe(
      "A debit or a credit, not both",
    );
    expect(lineProblem(line({ account_id: "a1100", credit: "5" }), "receivable")).toBe(
      "A receivables line needs its customer",
    );
    expect(lineProblem(line({ account_id: "a2100", debit: "5" }), "payable")).toBe(
      "A payables line needs its supplier",
    );
    expect(lineProblem(line({ account_id: "a6100", debit: "5.123" }), "expense")).toBe(
      "Amounts are digits, two decimals",
    );
  });

  it("enables Send for approval only at a difference of 0.00", () => {
    const coast = { id: "c1", name: "Coast Care Pharmacy" };
    const ready = [
      line({ account_id: "a6100", debit: "120.60" }),
      line({ account_id: "a1100", customer: coast, credit: "120.60" }),
    ];
    expect(canSend(ready, kindOf, "Write off", "b1")).toBe(true);
    expect(canSend(ready, kindOf, " ", "b1")).toBe(false);
    expect(canSend(ready, kindOf, "Write off", "")).toBe(false);
    expect(
      canSend([ready[0]!, { ...ready[1]!, credit: "120.00" }], kindOf, "Write off", "b1"),
    ).toBe(false);
    expect(canSend([ready[0]!], kindOf, "Write off", "b1")).toBe(false);
  });

  it("sends amounts normalized and partners only where the account needs them", () => {
    const body = adjustmentBody(
      [
        line({ account_id: "a6100", debit: "1,200.5", customer: { id: "c1", name: "x" } }),
        line({ account_id: "a1100", customer: { id: "c1", name: "x" }, credit: "1200.50" }),
      ],
      kindOf,
    );
    expect(body).toEqual([
      {
        account_id: "a6100",
        customer_id: null,
        supplier_id: null,
        description: null,
        debit: "1200.50",
        credit: null,
      },
      {
        account_id: "a1100",
        customer_id: "c1",
        supplier_id: null,
        description: null,
        debit: null,
        credit: "1200.50",
      },
    ]);
  });

  it("starts from a set-aside statement line on the money's side", () => {
    const out = linesFromStatement("-350.00", "mpesa");
    expect(out.map((l) => [l.account_id, l.debit, l.credit])).toEqual([
      ["", "350.00", ""],
      ["mpesa", "", "350.00"],
    ]);
    const inn = linesFromStatement("1000.00", "bank");
    expect(inn.map((l) => [l.account_id, l.debit, l.credit])).toEqual([
      ["bank", "1000.00", ""],
      ["", "", "1000.00"],
    ]);
  });
});

function adjustment(over: Partial<Adjustment>): Adjustment {
  return {
    id: "a1",
    code: "MA-2026-00001",
    branch_id: "b1",
    branch_name: "Mombasa",
    date: "2026-12-08",
    description: "Write off",
    statement_line_id: null,
    statement_reference: null,
    total: "120.60",
    status: "awaiting_approval",
    created_by: finance.user_id,
    created_by_name: finance.display_name,
    created_at: "2026-12-08T09:40:00Z",
    decided_by: null,
    decided_by_name: null,
    decided_at: null,
    decision_comment: null,
    posted_by_name: null,
    posted_at: null,
    entry_id: null,
    entry_code: null,
    lines: [],
    version: 1,
    ...over,
  };
}

describe("manual adjustment steps", () => {
  it("lets the director approve and finance post, never the same person twice", () => {
    const waiting = adjustment({});
    expect(adjustmentSteps(waiting, closeAccess(director), director)).toEqual([
      "approve",
      "reject",
    ]);
    expect(adjustmentSteps(waiting, closeAccess(finance), finance)).toEqual(["cancel"]);
    const approved = adjustment({ status: "approved", decided_by: director.user_id });
    expect(adjustmentSteps(approved, closeAccess(finance), finance)).toEqual(["post", "cancel"]);
    expect(adjustmentSteps(approved, closeAccess(director), director)).toEqual([]);
    const mine = adjustment({ created_by: director.user_id });
    expect(adjustmentSteps(mine, closeAccess(director), director)).toEqual([]);
    expect(
      adjustmentSteps(adjustment({ status: "posted" }), closeAccess(finance), finance),
    ).toEqual([]);
  });
});

describe("summary journals", () => {
  const row = (journal: string, account: string, debit: string, credit: string): SummaryLine => ({
    journal_id: journal,
    journal_code: journal,
    journal_name: journal,
    account_id: account,
    account_code: account,
    account_name: account,
    package_code: null,
    debit,
    credit,
    entries: 1,
  });

  it("groups lines under their journal with its totals", () => {
    const groups = byJournal([
      row("ADJ", "1100", "0.00", "120.60"),
      row("ADJ", "6100", "120.60", "0.00"),
      row("SAL", "1100", "9500.00", "0.00"),
    ]);
    expect(groups.map((g) => [g.journal_code, g.lines.length, g.debit, g.credit])).toEqual([
      ["ADJ", 2, "120.60", "120.60"],
      ["SAL", 1, "9500.00", "0.00"],
    ]);
  });
});
