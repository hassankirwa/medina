import { describe, expect, it } from "vitest";
import { personas } from "../../mocks/personas";
import { parseCsv } from "../../mocks/customers";
import {
  confirmedRows,
  filterCount,
  isRowFilter,
  rowName,
  rowsFor,
  toCreate,
} from "./customerImport";
import type { CustomerImport, CustomerImportRow } from "./importApi";
import { customerAccess } from "./labels";

const row = (
  n: number,
  status: CustomerImportRow["status"],
  name = `Row ${n}`,
): CustomerImportRow => ({
  row: n,
  values: { name },
  status,
  errors: [],
  notes: [],
  candidates: [],
  same_as_row: null,
  existing: null,
  outcome: null,
});

const rows = [
  row(2, "ok"),
  row(3, "error"),
  row(4, "duplicate"),
  row(5, "duplicate"),
  row(6, "existing"),
];
const run = {
  rows,
  counts: { total: 5, ok: 1, duplicate: 2, existing: 1, error: 1, created: null, skipped: null },
} as unknown as CustomerImport;

describe("customer import rows", () => {
  it("filters by status", () => {
    expect(rowsFor(rows, "all")).toHaveLength(5);
    expect(rowsFor(rows, "duplicate").map((r) => r.row)).toEqual([4, 5]);
    expect(filterCount(run, "error")).toBe(1);
    expect(filterCount(run, "all")).toBe(5);
    expect(isRowFilter("duplicate")).toBe(true);
    expect(isRowFilter("bogus")).toBe(false);
  });

  it("confirms only ticked possible duplicates", () => {
    expect(confirmedRows(rows, new Set([5, 2, 3, 4]))).toEqual([4, 5]);
    expect(toCreate(run, new Set([5]))).toBe(2);
    expect(toCreate(run, new Set())).toBe(1);
  });

  it("names a row without a name", () => {
    expect(rowName(row(9, "error", " "))).toBe("(no name)");
  });
});

describe("import access", () => {
  const me = (id: string) => {
    const p = personas.find((x) => x.id === id)!;
    if ("error" in p.me) throw new Error("not provisioned");
    return p.me;
  };
  it("lets the head of branch check and apply, not telesales", () => {
    expect(customerAccess(me("head")).importStage).toBe(true);
    expect(customerAccess(me("head")).importApply).toBe(true);
    expect(customerAccess(me("agent")).importStage).toBe(false);
  });
});

describe("mock CSV reading", () => {
  it("reads quoted cells and drops blank rows", () => {
    expect(parseCsv('a,b\r\n"x, y","say ""hi"""\n\n')).toEqual([
      ["a", "b"],
      ["x, y", 'say "hi"'],
    ]);
  });
});
