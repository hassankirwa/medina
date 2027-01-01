//! The parts every list import screen shares (customers, suppliers): the upload box, a checked
//! run with its rows and the apply button, and the past runs. Each screen gives its own words
//! and what its rows link to.

import type { UseMutationResult, UseQueryResult } from "@tanstack/react-query";
import clsx from "clsx";
import { Check, Download, FileUp, History } from "lucide-react";
import { useState, type FormEvent, type ReactNode } from "react";
import type { ApiError } from "../api/client";
import { Loading } from "../features/products/ProductsShell";
import { formatDate } from "../features/products/stockLabels";
import { useIdempotencyKey } from "../lib/idempotency";
import { ErrorNotice } from "./ErrorNotice";
import {
  confirmedRows,
  filterCount,
  rowFilters,
  rowName,
  rowsFor,
  rowStatus,
  toCreate,
  type ImportRow,
  type ImportRun,
  type ImportSummary,
  type RowFilter,
} from "./importRows";
import { Spinner } from "./Spinner";

/** A screen's words. */
export interface ImportWords {
  /** One record and several: "customer", "customers". */
  one: string;
  many: string;
  /** A row already in Medina: "Already imported". */
  existing: string;
  /** API error codes in the screen's words. */
  errors: Record<string, string>;
  /** What a row waiting for a tick is called; a possible duplicate unless said. */
  confirm?: { status: string; filter: string; tick: string };
  /** What applying does; "Create" and "created" unless said. */
  verb?: { act: string; done: string };
  /** False when a row holds no list of phone numbers. */
  phones?: boolean;
  /** Which rows are left out, after the count to be created. */
  leftOut?: string;
}

const CREATE = { act: "Create", done: "created" };

const count = (n: number, w: ImportWords) => `${n} ${n === 1 ? w.one : w.many}`;

export function ImportUpload({
  words,
  template,
  check,
  onChecked,
}: {
  words: ImportWords;
  template: UseMutationResult<string, ApiError, void>;
  check: UseMutationResult<ImportRun, ApiError, File>;
  onChecked: (id: string) => void;
}) {
  const [file, setFile] = useState<File | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!file) return;
    check.mutate(file, { onSuccess: (r) => onChecked(r.id) });
  };

  return (
    <section
      aria-labelledby="upload-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 id="upload-heading" className="text-xl font-bold">
            Upload {/^[aeiou]/.test(words.one) ? "an" : "a"} {words.one} list
          </h2>
          <p className="mt-1 text-sm text-ink-subtle">
            Excel or CSV, up to 5,000 rows. Columns are matched by name; the template lists them.
            {words.phones !== false && " Separate several phone numbers with “;”."}
          </p>
        </div>
        <button
          type="button"
          className="btn btn-outline"
          disabled={template.isPending}
          onClick={() => template.mutate()}
        >
          <Download aria-hidden className="size-4" /> Download template
        </button>
      </div>
      {template.error && <ErrorNotice error={template.error} />}
      <form onSubmit={submit} className="flex flex-wrap items-end gap-3">
        <label className="min-w-0 flex-1 basis-72">
          <span className="mb-1.5 block text-sm font-semibold text-ink">
            {words.one.charAt(0).toUpperCase() + words.one.slice(1)} list file
          </span>
          <input
            type="file"
            accept=".xlsx,.xls,.csv"
            className="min-h-11 w-full min-w-0 rounded-control border border-dashed border-brand-300 bg-white/80 px-3 py-2 text-sm file:mr-3 file:rounded-full file:border-0 file:bg-brand-50 file:px-3 file:py-1.5 file:font-semibold file:text-brand-700"
            onChange={(e) => {
              setFile(e.target.files?.[0] ?? null);
              check.reset();
            }}
          />
        </label>
        <button type="submit" className="btn btn-primary" disabled={!file || check.isPending}>
          {check.isPending ? <Spinner /> : <FileUp aria-hidden className="size-4" />} Check file
        </button>
      </form>
      {check.error && <ErrorNotice error={check.error} friendly={words.errors} />}
    </section>
  );
}

export function ImportRunView<R extends ImportRow>({
  words,
  run,
  canApply,
  apply,
  only,
  row,
}: {
  words: ImportWords;
  run: ImportRun<R>;
  canApply: boolean;
  apply: UseMutationResult<ImportRun<R>, ApiError, { id: string; confirm: number[]; key: string }>;
  /** One more way to narrow the rows shown. */
  only?: { label: string; test: (r: R) => boolean };
  row: (r: R, tick: RowTick) => ReactNode;
}) {
  const [narrowed, setNarrowed] = useState(false);
  const verb = words.verb ?? CREATE;
  const [filter, setFilter] = useState<RowFilter>("all");
  const [ticked, setTicked] = useState<Set<number>>(new Set());
  const { key, renew } = useIdempotencyKey();
  const applied = run.status === "applied";
  const rows = rowsFor(run.rows, filter).filter((r) => !narrowed || !only || only.test(r));
  const creating = toCreate(run, ticked);

  const tick = (n: number, on: boolean) =>
    setTicked((t) => {
      const next = new Set(t);
      if (on) next.add(n);
      else next.delete(n);
      return next;
    });

  const submit = () =>
    apply.mutate(
      { id: run.id, confirm: confirmedRows(run.rows, ticked), key: key() },
      { onSuccess: renew },
    );

  return (
    <section aria-labelledby="run-heading" className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 id="run-heading" className="text-xl font-bold break-words">
            {run.file_name}
          </h2>
          <p className="mt-1 text-sm text-ink-subtle">
            Checked by {run.checked_by_name} on {formatDate(run.checked_at)}
            {applied && run.applied_at && (
              <>
                {" "}
                · applied by {run.applied_by_name} on {formatDate(run.applied_at)}
              </>
            )}
          </p>
        </div>
        <span
          className={clsx(
            "chip",
            applied ? "bg-success-50 text-success" : "bg-warning-50 text-warning",
          )}
        >
          {applied ? "Applied" : "Checked, not applied"}
        </span>
      </div>

      {applied ? (
        <p className="rounded-control bg-success-50 px-4 py-3 text-sm text-success" role="status">
          <Check aria-hidden className="mr-1 inline size-4" />
          {count(run.counts.created ?? 0, words)} {verb.done}, {run.counts.skipped ?? 0}{" "}
          {run.counts.skipped === 1 ? "row" : "rows"} left out.
        </p>
      ) : null}

      <details className="text-sm">
        <summary className="cursor-pointer font-semibold text-ink">
          Columns read ({run.columns.filter((c) => c.field).length} of {run.columns.length})
        </summary>
        <ul className="mt-2 flex flex-wrap gap-2">
          {run.columns.map((c) => (
            <li
              key={c.file_column}
              className={clsx(
                "chip border border-line px-2.5 py-1",
                c.field ? "bg-white text-ink" : "bg-surface text-ink-subtle",
              )}
            >
              {c.file_column} → {c.field ?? "ignored"}
            </li>
          ))}
        </ul>
      </details>

      <div role="group" aria-label="Show rows" className="flex flex-wrap gap-2">
        {rowFilters(words.existing, words.confirm?.filter).map((f) => (
          <button
            key={f.value}
            type="button"
            aria-pressed={filter === f.value}
            onClick={() => setFilter(f.value)}
            className={clsx(
              "chip border px-2.5 py-1",
              filter === f.value
                ? "border-brand-600 bg-brand-50 text-brand-700"
                : "border-line bg-white text-ink",
            )}
          >
            {f.label} <span className="font-bold">{filterCount(run, f.value)}</span>
          </button>
        ))}
        {only && (
          <label className="ml-auto flex items-center gap-2 text-sm font-semibold">
            <input
              type="checkbox"
              className="size-4 accent-brand-600"
              checked={narrowed}
              onChange={(e) => setNarrowed(e.target.checked)}
            />
            {only.label} ({run.rows.filter(only.test).length})
          </label>
        )}
      </div>

      {rows.length === 0 ? (
        <p className="text-sm text-ink-subtle">No rows here.</p>
      ) : (
        <ul className="divide-y divide-line rounded-card border border-line bg-white">
          {rows.map((r) =>
            row(r, {
              ticked: ticked.has(r.row),
              onTick: canApply && !applied ? (on) => tick(r.row, on) : undefined,
            }),
          )}
        </ul>
      )}

      {!applied &&
        (canApply ? (
          <div className="flex flex-col items-end gap-2">
            {apply.error && (
              <ErrorNotice error={apply.error} friendly={words.errors} className="self-stretch" />
            )}
            <p className="text-sm text-ink-subtle">
              {count(creating, words)} will be {verb.done}.{" "}
              {words.leftOut ??
                `Rows with errors and rows ${words.existing.toLowerCase().replace("medina", "Medina")} are left out.`}
            </p>
            <button
              type="button"
              className="btn btn-primary"
              disabled={creating === 0 || apply.isPending}
              onClick={submit}
            >
              {apply.isPending ? <Spinner /> : <Check aria-hidden className="size-4" />} {verb.act}{" "}
              {count(creating, words)}
            </button>
          </div>
        ) : (
          <p className="text-sm text-ink-subtle">
            Someone with import approval applies this check.
          </p>
        ))}
    </section>
  );
}

/** Ticking a possible duplicate as a different record; no `onTick`, no box. */
export interface RowTick {
  ticked: boolean;
  onTick?: (on: boolean) => void;
}

export function ImportRowItem({
  words,
  r,
  tick,
  detail,
  created,
  existing,
  candidates = [],
  why = [],
  note,
}: {
  words: ImportWords;
  r: ImportRow;
  tick: RowTick;
  /** The row's other values, in one line. */
  detail: string;
  /** Links, when there is something to link to. */
  created?: ReactNode;
  existing?: ReactNode;
  candidates?: ReactNode[];
  /** Other reasons the row waits for a tick. */
  why?: string[];
  /** Why the row will be left out. */
  note?: string | null;
}) {
  const status = rowStatus(r.status, words.existing, words.confirm?.status);
  return (
    <li className="flex flex-col gap-1.5 px-4 py-3" aria-label={`Row ${r.row}: ${rowName(r)}`}>
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-xs text-ink-subtle">Row {r.row}</span>
        <span className="font-semibold text-ink">{rowName(r)}</span>
        <span className={clsx("chip px-2 py-0.5 text-xs", status.tone)}>{status.label}</span>
        {created}
      </div>
      {detail && <p className="text-sm text-ink-subtle">{detail}</p>}
      {r.errors.length > 0 && (
        <ul className="list-disc pl-5 text-sm text-danger">
          {r.errors.map((e, i) => (
            <li key={i}>
              <span className="font-mono text-xs">{e.field}</span> {e.message}
            </li>
          ))}
        </ul>
      )}
      {existing && <p className="text-sm">{existing}; changes are not imported.</p>}
      {r.same_as_row != null && (
        <p className="text-sm text-warning">
          May be the same {words.one} as row {r.same_as_row}.
        </p>
      )}
      {candidates.length > 0 && (
        <ul className="text-sm">
          {candidates.map((c, i) => (
            <li key={i}>May be {c}</li>
          ))}
        </ul>
      )}
      {why.length > 0 && (
        <ul className="list-disc pl-5 text-sm text-warning">
          {why.map((w) => (
            <li key={w}>{w}</li>
          ))}
        </ul>
      )}
      {r.notes.length > 0 && <p className="text-xs text-ink-subtle">{r.notes.join(" · ")}</p>}
      {note && <p className="text-sm text-ink-subtle">Left out: {note}</p>}
      {r.outcome?.kind === "skipped" && r.outcome.reason && (
        <p className="text-sm text-ink-subtle">Left out: {r.outcome.reason}</p>
      )}
      {r.status === "duplicate" && tick.onTick && (
        <label className="flex items-center gap-2 text-sm font-semibold">
          <input
            type="checkbox"
            className="size-4 accent-brand-600"
            checked={tick.ticked}
            onChange={(e) => tick.onTick?.(e.target.checked)}
          />
          {words.confirm?.tick ?? `A different ${words.one}: create it`}
        </label>
      )}
    </li>
  );
}

export function ImportRuns({
  runs,
  current,
  created = "Created",
  link,
}: {
  runs: UseQueryResult<{ items: ImportSummary[] }, ApiError>;
  current?: string;
  /** Heading of the count applied. */
  created?: string;
  /** A link opening the run. */
  link: (r: ImportSummary) => ReactNode;
}) {
  return (
    <section aria-labelledby="runs-heading" className="glass flex flex-col gap-3 px-5 py-5 sm:px-7">
      <h2 id="runs-heading" className="flex items-center gap-2 text-xl font-bold">
        <History aria-hidden className="size-5 text-brand-600" /> Past imports
      </h2>
      {runs.isPending ? (
        <Loading />
      ) : runs.error ? (
        <ErrorNotice error={runs.error} />
      ) : runs.data.items.length === 0 ? (
        <p className="text-sm text-ink-subtle">No imports yet.</p>
      ) : (
        <div className="overflow-x-auto rounded-card border border-line bg-white">
          <table className="w-full text-sm">
            <thead className="bg-surface text-left text-xs text-ink-subtle">
              <tr>
                <th className="px-3 py-2 font-semibold">File</th>
                <th className="px-3 py-2 font-semibold">Status</th>
                <th className="px-3 py-2 text-right font-semibold">Rows</th>
                <th className="px-3 py-2 text-right font-semibold">{created}</th>
                <th className="px-3 py-2 font-semibold">Checked</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {runs.data.items.map((r) => (
                <tr key={r.id} className={clsx(r.id === current && "bg-brand-50")}>
                  <td className="px-3 py-2">{link(r)}</td>
                  <td className="px-3 py-2">{r.status === "applied" ? "Applied" : "Checked"}</td>
                  <td className="px-3 py-2 text-right">{r.counts.total}</td>
                  <td className="px-3 py-2 text-right">{r.counts.created ?? "—"}</td>
                  <td className="px-3 py-2 whitespace-nowrap">
                    {r.checked_by_name} · {formatDate(r.checked_at)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
