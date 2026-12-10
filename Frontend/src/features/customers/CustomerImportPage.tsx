//! Customers → Import (/customers/import?run=), plan `sales-customers` phase 1b, in the
//! pattern of the price import (B2). Download the template, upload a customer list (.xlsx,
//! .xls or .csv), read every row's check (ready, possible duplicate, already imported,
//! error), tick the possible duplicates that are different customers, then apply: the ready
//! and ticked rows become customers in one go. Errors and rows already imported are never
//! applied; a credit limit in the file is kept on the row and never set. Past runs below.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, Download, FileUp, History } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import {
  confirmedRows,
  filterCount,
  ROW_FILTERS,
  ROW_STATUS,
  rowName,
  rowsFor,
  toCreate,
  type RowFilter,
} from "./customerImport";
import { CustomersShell } from "./CustomersShell";
import { creditAccess } from "./credit";
import { useRaiseImportLimits } from "./creditApi";
import {
  useApplyCustomerImport,
  useCheckCustomerImport,
  useCustomerImport,
  useCustomerImports,
  useDownloadCustomerTemplate,
  type CustomerImport,
  type CustomerImportRow,
} from "./importApi";
import { CUSTOMER_ERROR, customerAccess, DUPLICATE_REASON } from "./labels";

export interface CustomerImportSearch {
  /** The run on screen. */
  run?: string;
}

const IMPORT_ERROR: Record<string, string> = {
  ...CUSTOMER_ERROR,
  FILE_ALREADY_IMPORTED: "This file was already imported. Nothing was created.",
};

export function CustomerImportPage({ run }: CustomerImportSearch) {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const credit = creditAccess(me);
  const may = access.importStage || access.importApply;
  return (
    <CustomersShell tab="import" crumbs={[{ label: "Import" }]}>
      {may ? (
        <div className="mx-auto flex max-w-6xl flex-col gap-6">
          <header className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Import customers</h1>
            <p className="mt-1 max-w-2xl text-ink-subtle">
              Bring an existing customer list into Medina. Every row is checked first; nothing is
              created until the check is applied. Changes to customers already imported are not
              applied, and credit limits are kept for credit control, never set.
            </p>
          </header>
          {access.importStage && <Upload />}
          {run && <Run id={run} canApply={access.importApply} canRaise={credit.manage} />}
          <Runs current={run} />
        </div>
      ) : (
        <NoAccess what="Customer import" />
      )}
    </CustomersShell>
  );
}

function Upload() {
  const navigate = useNavigate();
  const template = useDownloadCustomerTemplate();
  const check = useCheckCustomerImport();
  const [file, setFile] = useState<File | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!file) return;
    check.mutate(file, {
      onSuccess: (r) => void navigate({ to: "/customers/import", search: { run: r.id } }),
    });
  };

  return (
    <section
      aria-labelledby="upload-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 id="upload-heading" className="text-xl font-bold">
            Upload a customer list
          </h2>
          <p className="mt-1 text-sm text-ink-subtle">
            Excel or CSV, up to 5,000 rows. Columns are matched by name; the template lists them.
            Separate several phone numbers with “;”.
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
          <span className="mb-1.5 block text-sm font-semibold text-ink">Customer list file</span>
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
      {check.error && <ErrorNotice error={check.error} friendly={IMPORT_ERROR} />}
    </section>
  );
}

function Run({ id, canApply, canRaise }: { id: string; canApply: boolean; canRaise: boolean }) {
  const run = useCustomerImport(id);
  if (run.isPending) return <Loading />;
  if (run.error) return <ErrorNotice error={run.error} friendly={IMPORT_ERROR} />;
  // A new run starts with nothing ticked and no filter.
  return (
    <>
      <RunView key={run.data.id} run={run.data} canApply={canApply} />
      {canRaise && run.data.status === "applied" && withLimits(run.data) > 0 && (
        <RaiseLimits key={`limits-${run.data.id}`} run={run.data} />
      )}
    </>
  );
}

/** Customers this run created whose file row carried a credit limit. */
function withLimits(run: CustomerImport): number {
  return run.rows.filter((r) => r.outcome?.kind === "created" && r.values.credit_limit?.trim())
    .length;
}

/** Phase 2: the opening limits an import kept become requests a director decides. */
function RaiseLimits({ run }: { run: CustomerImport }) {
  const raise = useRaiseImportLimits(run.id);
  const n = withLimits(run);
  const done = raise.data;
  return (
    <section
      aria-labelledby="limits-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="limits-heading" className="text-xl font-bold">
        Credit limits from this file
      </h2>
      <p className="text-sm text-ink-subtle">
        {n} {n === 1 ? "customer" : "customers"} created by this import had a credit limit in the
        file. Raise a limit request for each; a director approves them. Limits are never set
        directly.
      </p>
      {done ? (
        <div role="status" className="space-y-2 text-sm">
          <p className="font-semibold text-success">
            {done.raised.length} {done.raised.length === 1 ? "request" : "requests"} raised.
          </p>
          {done.raised.length > 0 && (
            <Link to="/customers/credit/requests" className="link">
              Open limit requests
            </Link>
          )}
          {done.skipped.length > 0 && (
            <ul className="list-disc pl-5 text-ink-subtle">
              {done.skipped.map((s) => (
                <li key={s.customer_code}>
                  {s.customer_code}: {s.reason}
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : (
        <div className="flex flex-col items-start gap-2">
          <ErrorNotice error={raise.error} friendly={IMPORT_ERROR} />
          <button
            type="button"
            className="btn btn-primary"
            disabled={raise.isPending}
            onClick={() => raise.mutate()}
          >
            {raise.isPending ? <Spinner /> : null} Raise limit requests
          </button>
        </div>
      )}
    </section>
  );
}

function RunView({ run, canApply }: { run: CustomerImport; canApply: boolean }) {
  const [filter, setFilter] = useState<RowFilter>("all");
  const [ticked, setTicked] = useState<Set<number>>(new Set());
  const apply = useApplyCustomerImport();
  const { key, renew } = useIdempotencyKey();
  const applied = run.status === "applied";
  const rows = rowsFor(run.rows, filter);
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
          {run.counts.created ?? 0} {run.counts.created === 1 ? "customer" : "customers"} created,{" "}
          {run.counts.skipped ?? 0} {run.counts.skipped === 1 ? "row" : "rows"} left out.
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
        {ROW_FILTERS.map((f) => (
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
      </div>

      {rows.length === 0 ? (
        <p className="text-sm text-ink-subtle">No rows here.</p>
      ) : (
        <ul className="divide-y divide-line rounded-card border border-line bg-white">
          {rows.map((r) => (
            <RowItem
              key={r.row}
              r={r}
              applied={applied}
              ticked={ticked.has(r.row)}
              onTick={canApply && !applied ? (on) => tick(r.row, on) : undefined}
            />
          ))}
        </ul>
      )}

      {!applied &&
        (canApply ? (
          <div className="flex flex-col items-end gap-2">
            {apply.error && (
              <ErrorNotice error={apply.error} friendly={IMPORT_ERROR} className="self-stretch" />
            )}
            <p className="text-sm text-ink-subtle">
              {creating} {creating === 1 ? "customer" : "customers"} will be created. Rows with
              errors and rows already imported are left out.
            </p>
            <button
              type="button"
              className="btn btn-primary"
              disabled={creating === 0 || apply.isPending}
              onClick={submit}
            >
              {apply.isPending ? <Spinner /> : <Check aria-hidden className="size-4" />} Create{" "}
              {creating} {creating === 1 ? "customer" : "customers"}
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

function RowItem({
  r,
  applied,
  ticked,
  onTick,
}: {
  r: CustomerImportRow;
  applied: boolean;
  ticked: boolean;
  onTick?: (on: boolean) => void;
}) {
  const status = ROW_STATUS[r.status];
  const v = r.values;
  const detail = [v.legacy_code, v.customer_type, v.home_branch_code, v.phone, v.town]
    .filter(Boolean)
    .join(" · ");
  return (
    <li className="flex flex-col gap-1.5 px-4 py-3" aria-label={`Row ${r.row}: ${rowName(r)}`}>
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-xs text-ink-subtle">Row {r.row}</span>
        <span className="font-semibold text-ink">{rowName(r)}</span>
        <span className={clsx("chip px-2 py-0.5 text-xs", status.tone)}>{status.label}</span>
        {r.outcome?.kind === "created" && r.outcome.customer_id && (
          <Link
            to="/customers/$customerId"
            params={{ customerId: r.outcome.customer_id }}
            className="link text-sm"
          >
            Created {r.outcome.customer_code}
          </Link>
        )}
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
      {r.existing && (
        <p className="text-sm">
          Legacy code {r.existing.legacy_code} is already{" "}
          <Link to="/customers/$customerId" params={{ customerId: r.existing.id }} className="link">
            {r.existing.code} {r.existing.name}
          </Link>
          ; changes are not imported.
        </p>
      )}
      {r.same_as_row !== null && (
        <p className="text-sm text-warning">May be the same customer as row {r.same_as_row}.</p>
      )}
      {r.candidates.length > 0 && (
        <ul className="text-sm">
          {r.candidates.map((c) => (
            <li key={c.id}>
              May be{" "}
              <Link to="/customers/$customerId" params={{ customerId: c.id }} className="link">
                {c.code} {c.name}
              </Link>{" "}
              <span className="text-ink-subtle">
                ({c.reasons.map((x) => DUPLICATE_REASON[x] ?? x).join(", ")})
              </span>
            </li>
          ))}
        </ul>
      )}
      {r.notes.length > 0 && <p className="text-xs text-ink-subtle">{r.notes.join(" · ")}</p>}
      {r.outcome?.kind === "skipped" && r.outcome.reason && (
        <p className="text-sm text-ink-subtle">Left out: {r.outcome.reason}</p>
      )}
      {r.status === "duplicate" && onTick && !applied && (
        <label className="flex items-center gap-2 text-sm font-semibold">
          <input
            type="checkbox"
            className="size-4 accent-brand-600"
            checked={ticked}
            onChange={(e) => onTick(e.target.checked)}
          />
          A different customer: create it
        </label>
      )}
    </li>
  );
}

function Runs({ current }: { current?: string }) {
  const runs = useCustomerImports(true);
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
                <th className="px-3 py-2 text-right font-semibold">Created</th>
                <th className="px-3 py-2 font-semibold">Checked</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {runs.data.items.map((r) => (
                <tr key={r.id} className={clsx(r.id === current && "bg-brand-50")}>
                  <td className="px-3 py-2">
                    <Link to="/customers/import" search={{ run: r.id }} className="link">
                      {r.file_name}
                    </Link>
                  </td>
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
