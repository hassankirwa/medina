import { describe, expect, it } from "vitest";
import {
  chequeStage,
  isMoneyIn,
  lineActions,
  nextChequeStep,
  payer,
  checkSplit,
  partlyMatched,
  STAGE_LABEL,
  queueCounts,
  statementJournals,
} from "./matching";
import type { StatementLine } from "./matchingApi";

// Made-up lines: references, phones and names are synthetic.
function line(over: Partial<StatementLine>): StatementLine {
  return {
    id: "l1",
    import_id: "i1",
    journal_id: "j1",
    journal_name: "M-Pesa",
    source: "mpesa",
    row: 6,
    date: "2026-12-07",
    time: "09:14:22",
    reference: "QL3M8XYZ1A",
    details: null,
    payer_phone: "+254712000412",
    payer_name: "AMINA HASSAN",
    account_ref: "CUS-00118",
    amount: "30000.00",
    status: "unmatched",
    customer_id: null,
    customer_code: null,
    customer_name: null,
    reason: null,
    confidence: null,
    payment_id: null,
    payment_code: null,
    set_aside_reason: null,
    decided_by_name: null,
    decided_at: null,
    open_amount: "30000.00",
    parts: [],
    version: 1,
    ...over,
  };
}

describe("queue counts", () => {
  it("counts lines and sums money per queue in whole cents", () => {
    const counts = queueCounts([
      line({ status: "suggested", amount: "3500.00" }),
      line({ status: "suggested", amount: "0.10" }),
      line({ status: "suggested", amount: "0.20" }),
      line({ status: "set_aside", amount: "-33.00" }),
    ]);
    expect(counts.suggested).toEqual({ count: 3, total: "3500.30" });
    expect(counts.set_aside).toEqual({ count: 1, total: "-33.00" });
    expect(counts.matched).toEqual({ count: 0, total: "0.00" });
  });
});

describe("line actions", () => {
  it("offers confirm on a suggestion, match and set aside on money in", () => {
    const s = line({ status: "suggested", reason: "phone", customer_id: "c1" });
    expect(lineActions(s, true)).toEqual(["confirm", "match", "set_aside"]);
    expect(lineActions(line({}), true)).toEqual(["match", "set_aside"]);
  });

  it("never matches money out; a returned cheque is bounced or set aside", () => {
    expect(isMoneyIn(line({ amount: "-350.00" }))).toBe(false);
    expect(lineActions(line({ amount: "-350.00" }), true)).toEqual(["set_aside"]);
    const bounce = line({
      amount: "-9500.00",
      status: "suggested",
      reason: "bounce",
      customer_id: "c1",
    });
    expect(lineActions(bounce, true)).toEqual(["bounce", "set_aside"]);
  });

  it("offers nothing on decided lines or to readers", () => {
    expect(lineActions(line({ status: "matched" }), true)).toEqual([]);
    expect(lineActions(line({ status: "set_aside" }), true)).toEqual([]);
    expect(lineActions(line({}), false)).toEqual([]);
  });
});

describe("payer", () => {
  it("joins the name and phone the statement gives", () => {
    expect(payer(line({}))).toBe("AMINA HASSAN · +254712000412");
    expect(payer(line({ payer_name: null, payer_phone: null }))).toBeNull();
  });
});

describe("cheques", () => {
  const c = { banked_on: null, cleared_on: null, bounced_at: null };
  it("moves received → banked → cleared; a bounced cheque stops", () => {
    expect(chequeStage(c)).toBe("received");
    expect(nextChequeStep(c)).toBe("banked");
    expect(nextChequeStep({ ...c, banked_on: "2026-12-03" })).toBe("cleared");
    expect(chequeStage({ ...c, banked_on: "2026-12-03", cleared_on: "2026-12-05" })).toBe(
      "cleared",
    );
    expect(nextChequeStep({ ...c, banked_on: "2026-12-03", cleared_on: "2026-12-05" })).toBeNull();
    const bounced = { ...c, banked_on: "2026-12-03", bounced_at: "2026-12-06T08:00:00Z" };
    expect(chequeStage(bounced)).toBe("bounced");
    expect(nextChequeStep(bounced)).toBeNull();
  });
  it("shows a cheque reversed as entered in error as reversed, not bounced", () => {
    const keyed = {
      ...c,
      reversed_at: "2026-12-06T08:00:00Z",
      reversal_kind: "entered_in_error" as const,
    };
    expect(chequeStage(keyed)).toBe("reversed");
    expect(STAGE_LABEL[chequeStage(keyed)]).toBe("Reversed (entered in error)");
    expect(nextChequeStep(keyed)).toBeNull();
  });
});

describe("statement journals", () => {
  it("keeps the active journals of the source", () => {
    const js = [
      { id: "a", kind: "mpesa", active: true },
      { id: "b", kind: "bank", active: true },
      { id: "c", kind: "bank", active: false },
    ];
    expect(statementJournals(js, "bank").map((j) => j.id)).toEqual(["b"]);
  });
});

describe("splits", () => {
  it("adds up exactly, each customer once", () => {
    const ok = checkSplit(
      [
        { customerId: "a", amount: "9,000" },
        { customerId: "b", amount: "6000.00" },
      ],
      "15000.00",
      2,
    );
    expect(ok.errors).toEqual([]);
    expect(ok.parts).toEqual([
      { customer_id: "a", amount: "9000.00" },
      { customer_id: "b", amount: "6000.00" },
    ]);
    const short = checkSplit([{ customerId: "a", amount: "9000" }], "15000.00", 2);
    expect(short.left).toBe("6000.00");
    expect(short.errors).toContain("Split between at least 2 customers.");
    const twice = checkSplit(
      [
        { customerId: "a", amount: "1" },
        { customerId: "a", amount: "1" },
      ],
      "2.00",
      2,
    );
    expect(twice.errors[0]).toMatch(/already in the split/);
    expect(checkSplit([{ customerId: "c", amount: "6000" }], "6000.00", 1).errors).toEqual([]);
  });
  it("knows a line with live parts", () => {
    expect(partlyMatched({ parts: [] })).toBe(false);
    expect(partlyMatched({ parts: [{ undone_at: "2026-12-10T08:00:00Z" } as never] })).toBe(false);
    expect(partlyMatched({ parts: [{ undone_at: null } as never] })).toBe(true);
  });
});
