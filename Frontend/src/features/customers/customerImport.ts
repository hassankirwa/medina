//! Pure helpers for the customer import screen: filtering rows by what the check found, the
//! words for each status, and which possible duplicates the person confirmed.

import type { CustomerImport, CustomerImportRow, CustomerImportRowStatus } from "./importApi";

export type RowFilter = "all" | CustomerImportRowStatus;

export const ROW_FILTERS: Array<{ value: RowFilter; label: string }> = [
  { value: "all", label: "All" },
  { value: "ok", label: "Ready" },
  { value: "duplicate", label: "Possible duplicates" },
  { value: "existing", label: "Already imported" },
  { value: "error", label: "Errors" },
];

export const ROW_STATUS: Record<CustomerImportRowStatus, { label: string; tone: string }> = {
  ok: { label: "Ready", tone: "bg-success-50 text-success" },
  duplicate: { label: "Possible duplicate", tone: "bg-warning-50 text-warning" },
  existing: { label: "Already imported", tone: "bg-surface text-ink-subtle" },
  error: { label: "Error", tone: "bg-danger-50 text-danger" },
};

export function isRowFilter(v: unknown): v is RowFilter {
  return ROW_FILTERS.some((f) => f.value === v);
}

export function rowsFor(rows: CustomerImportRow[], filter: RowFilter): CustomerImportRow[] {
  return filter === "all" ? rows : rows.filter((r) => r.status === filter);
}

/** How many rows each filter shows. */
export function filterCount(run: CustomerImport, filter: RowFilter): number {
  return filter === "all" ? run.counts.total : run.counts[filter];
}

/** Rows to send as confirmed: only possible duplicates the person ticked. */
export function confirmedRows(rows: CustomerImportRow[], ticked: ReadonlySet<number>): number[] {
  return rows
    .filter((r) => r.status === "duplicate" && ticked.has(r.row))
    .map((r) => r.row)
    .sort((a, b) => a - b);
}

/** How many customers applying would create now. */
export function toCreate(run: CustomerImport, ticked: ReadonlySet<number>): number {
  return run.counts.ok + confirmedRows(run.rows, ticked).length;
}

/** The row's name as typed, or a stand-in. */
export function rowName(r: CustomerImportRow): string {
  return r.values.name?.trim() || "(no name)";
}
