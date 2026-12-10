import { describe, expect, it } from "vitest";
import {
  SAMPLE_CREDIT_CONTROL,
  checkCreditControl,
  checkPromise,
  checkWriteOff,
  cleanMoney,
  evidenceProblem,
  hasErrors,
  isAutoHold,
  ruleStates,
  suggestionText,
  writeOffDecision,
  writeOffTotal,
} from "./creditControl";

const finding = (rule: string, mode = "hold") => ({ rule, mode, key: rule, text: `${rule} found` });

describe("credit rules", () => {
  it("reads each rule's state from the last run", () => {
    const states = ruleStates({
      as_of: "2026-12-10",
      evaluated_at: "2026-12-10T03:00:00Z",
      exempt: false,
      holds: [finding("bounced_cheque")],
      warnings: [finding("broken_promise", "warn")],
      waived: [finding("overdue")],
    });
    expect(states.map((s) => [s.rule, s.state])).toEqual([
      ["overdue", "waived"],
      ["over_limit", "clear"],
      ["bounced_cheque", "fired"],
      ["broken_promise", "warned"],
    ]);
    expect(ruleStates(null).every((s) => s.state === "clear")).toBe(true);
  });

  it("knows an auto-hold from a person's hold", () => {
    expect(isAutoHold({ status: "on_hold", status_source: "credit_rule" })).toBe(true);
    expect(isAutoHold({ status: "on_hold", status_source: "person" })).toBe(false);
    expect(isAutoHold({ status: "blocked", status_source: "credit_rule" })).toBe(false);
  });

  it("words the suggested limit", () => {
    expect(suggestionText({ kind: "cash_customer" })).toMatch(/Cash customer/);
    expect(suggestionText({ kind: "not_enough_history", months: 1 })).toMatch(/1 month of/);
    expect(suggestionText({ kind: "limit", amount: "40000.00", slow_payer: true })).toMatch(
      /Lowered one step/,
    );
    expect(suggestionText(null)).toMatch(/not run/);
  });

  it("checks the settings like the API", () => {
    expect(checkCreditControl(SAMPLE_CREDIT_CONTROL)).toEqual({});
    const e = checkCreditControl({
      ...SAMPLE_CREDIT_CONTROL,
      overdue: { ...SAMPLE_CREDIT_CONTROL.overdue, days: 400 },
      over_limit: { mode: "hold", percent: 40 },
      run_at: "25:00",
      suggested_limit: {
        ...SAMPLE_CREDIT_CONTROL.suggested_limit,
        cover: "3.5",
        min_months: 13,
        months: 12,
      },
      exempt: [{ customer_id: "c1", reason: " " }],
    });
    expect(Object.keys(e).sort()).toEqual([
      "value.exempt[0].reason",
      "value.over_limit.percent",
      "value.overdue.days",
      "value.run_at",
      "value.suggested_limit.cover",
      "value.suggested_limit.min_months",
    ]);
  });
});

describe("promises to pay", () => {
  it("needs an amount and a date at most 30 days ahead", () => {
    const today = "2026-12-10";
    expect(checkPromise({ amount: "5,000", due_on: "2026-12-18", note: "" }, today)).toEqual({});
    expect(checkPromise({ amount: "", due_on: "", note: "" }, today)).toEqual({
      amount: "Enter the amount promised.",
      due_on: "Choose the date.",
    });
    expect(checkPromise({ amount: "0", due_on: "2026-12-09", note: "" }, today)).toEqual({
      amount: "Enter an amount above 0.00.",
      due_on: "The date can't be in the past.",
    });
    expect(checkPromise({ amount: "10", due_on: "2027-01-10", note: "" }, today).due_on).toMatch(
      /At most 30 days ahead \(2027-01-09\)/,
    );
  });

  it("cleans typed money without floats", () => {
    expect(cleanMoney("12,400.5")).toBe("12400.50");
    expect(cleanMoney("KES 9500")).toBe("9500.00");
    expect(cleanMoney("1.234")).toBe("");
  });
});

describe("write-offs", () => {
  const line = (id: string, due: string, amount: string, picked = true) => ({
    line_id: id,
    document: id,
    balance_due: due,
    picked,
    amount,
  });

  it("keeps each amount at or under the balance due", () => {
    const e = checkWriteOff({
      customer: true,
      lines: [
        line("a", "9500.00", "9500.01"),
        line("b", "100.00", "0"),
        line("c", "5.00", "", false),
      ],
      reason: "",
      files: [],
    });
    expect(e.amounts).toEqual({
      a: "At most the balance due, 9500.00.",
      b: "Enter an amount above 0.00.",
    });
    expect(e.reason).toBeDefined();
    expect(hasErrors(e)).toBe(true);
    expect(
      hasErrors(
        checkWriteOff({
          customer: true,
          lines: [line("a", "9500.00", "9,500")],
          reason: "Closed",
          files: [],
        }),
      ),
    ).toBe(false);
    expect(writeOffTotal([line("a", "9500.00", "9,500"), line("b", "1.00", "1", false)])).toBe(
      950000n,
    );
  });

  it("takes at most five PDF, JPG or PNG files of 10 MB", () => {
    expect(evidenceProblem({ name: "letter.pdf", size: 1000, type: "application/pdf" })).toBeNull();
    expect(evidenceProblem({ name: "notes.docx", size: 1000, type: "" })).toMatch(/only PDF/);
    expect(
      evidenceProblem({ name: "big.png", size: 10 * 1024 * 1024 + 1, type: "image/png" }),
    ).toMatch(/larger than 10 MB/);
    const six = Array.from({ length: 6 }, (_, i) => ({
      name: `${i}.pdf`,
      size: 1,
      type: "application/pdf",
    }));
    expect(
      checkWriteOff({ customer: true, lines: [line("a", "1.00", "1")], reason: "x", files: six })
        .evidence,
    ).toBe("At most 5 files.");
  });

  it("never lets the maker decide", () => {
    expect(writeOffDecision({ status: "requested", requested_by: "u1" }, "u1")).toEqual({
      allowed: false,
      reason: "You created this. Another approver must decide.",
    });
    expect(writeOffDecision({ status: "requested", requested_by: "u1" }, "u2").allowed).toBe(true);
    expect(writeOffDecision({ status: "posted", requested_by: "u1" }, "u2").allowed).toBe(false);
  });
});
