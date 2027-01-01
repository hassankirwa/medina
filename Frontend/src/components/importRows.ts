//! Pure helpers for the list import screens (customers, suppliers): filtering rows by what the
//! check found, the words for each status, and which possible duplicates the person confirmed.

import type { Schemas } from "../api/client";

export type ImportRowStatus = Schemas["CustomerImportRowStatusDto"];

/** What the rows of every list import have. */
export interface ImportRow {
  row: number;
  values: Record<string, string>;
  status: ImportRowStatus;
  errors: Schemas["CustomerImportRowErrorDto"][];
  notes: string[];
  same_as_row?: number | null;
  outcome?: { kind: Schemas["CustomerImportOutcomeKindDto"]; reason?: string | null } | null;
}

export interface ImportRun<R extends ImportRow = ImportRow> extends ImportSummary {
  columns: Schemas["CustomerImportColumnDto"][];
  rows: R[];
}

export type ImportSummary = Schemas["CustomerImportSummaryDto"];

export type RowFilter = "all" | ImportRowStatus;

/** `existing` is the screen's own words for a row already in Medina, `confirm` for one that
 * waits for a tick. */
export function rowFilters(
  existing: string,
  confirm = "Possible duplicates",
): Array<{ value: RowFilter; label: string }> {
  return [
    { value: "all", label: "All" },
    { value: "ok", label: "Ready" },
    { value: "duplicate", label: confirm },
    { value: "existing", label: existing },
    { value: "error", label: "Errors" },
  ];
}

export function rowStatus(
  status: ImportRowStatus,
  existing: string,
  confirm = "Possible duplicate",
): { label: string; tone: string } {
  return {
    ok: { label: "Ready", tone: "bg-success-50 text-success" },
    duplicate: { label: confirm, tone: "bg-warning-50 text-warning" },
    existing: { label: existing, tone: "bg-surface text-ink-subtle" },
    error: { label: "Error", tone: "bg-danger-50 text-danger" },
  }[status];
}

export function rowsFor<R extends ImportRow>(rows: R[], filter: RowFilter): R[] {
  return filter === "all" ? rows : rows.filter((r) => r.status === filter);
}

/** How many rows each filter shows. */
export function filterCount(run: ImportRun, filter: RowFilter): number {
  return filter === "all" ? run.counts.total : run.counts[filter];
}

/** Rows to send as confirmed: only possible duplicates the person ticked. */
export function confirmedRows(rows: ImportRow[], ticked: ReadonlySet<number>): number[] {
  return rows
    .filter((r) => r.status === "duplicate" && ticked.has(r.row))
    .map((r) => r.row)
    .sort((a, b) => a - b);
}

/** How many records applying would create now. */
export function toCreate(run: ImportRun, ticked: ReadonlySet<number>): number {
  return run.counts.ok + confirmedRows(run.rows, ticked).length;
}

/** The row's name as typed, or a stand-in. */
export function rowName(r: ImportRow): string {
  return r.values.name?.trim() || "(no name)";
}
