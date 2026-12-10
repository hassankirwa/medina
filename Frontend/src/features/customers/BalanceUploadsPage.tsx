//! Customers → Credit control → Balance uploads (/customers/credit/uploads?run=), plan
//! `sales-customers` phase 2 (BD-48), in the pattern of the price and customer imports (B2).
//! Download the template, upload the balances from the current accounts system (.xlsx, .xls
//! or .csv: customer code, age bands, as-of date), read every row's check, then apply: the
//! ready rows become each customer's latest balance in one go. The same file is applied once.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, Download, FileUp, History } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { CreditShell } from "./CreditControlPage";
import { BANDS, CREDIT_ERROR, creditAccess, plain } from "./credit";
import {
  useApplyBalanceUpload,
  useBalanceUpload,
  useBalanceUploads,
  useCheckBalanceUpload,
  useDownloadBalanceTemplate,
  type BalanceUpload,
  type BalanceUploadRow,
} from "./creditApi";

export interface BalanceUploadsSearch {
  run?: string;
}

type RowFilter = "all" | "ok" | "error";

export function BalanceUploadsPage({ run }: BalanceUploadsSearch) {
  const me = useCurrentMe();
  const access = creditAccess(me);
  return (
    <CreditShell section="uploads" crumbs={[{ label: "Balance uploads" }]}>
      <header className="min-w-0">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Balance uploads</h1>
        <p className="mt-1 max-w-3xl text-ink-subtle">
          Until Medina keeps invoices, finance brings each customer's balance and age bands from the
          current accounts system. Every row is checked first; nothing is recorded until the check
          is applied.
        </p>
      </header>
      {access.manage && <Upload />}
      {run && <Run id={run} canApply={access.manage} />}
      <Runs current={run} />
    </CreditShell>
  );
}

function Upload() {
  const navigate = useNavigate();
  const template = useDownloadBalanceTemplate();
  const check = useCheckBalanceUpload();
  const [file, setFile] = useState<File | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!file) return;
    check.mutate(file, {
      onSuccess: (r) => void navigate({ to: "/customers/credit/uploads", search: { run: r.id } }),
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
            Upload balances
          </h2>
          <p className="mt-1 text-sm text-ink-subtle">
            Excel or CSV. One row per customer: customer code, the amounts not due and 1–30, 31–60,
            61–90 and 90+ days past due, and the as-of date. The bands must add up to the balance.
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
          <span className="mb-1.5 block text-sm font-semibold text-ink">Balance file</span>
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
      {check.error && <ErrorNotice error={check.error} friendly={CREDIT_ERROR} />}
    </section>
  );
}

function Run({ id, canApply }: { id: string; canApply: boolean }) {
  const run = useBalanceUpload(id);
  if (run.isPending) return <Loading />;
  if (run.error) return <ErrorNotice error={run.error} friendly={CREDIT_ERROR} />;
  return <RunView key={run.data.id} run={run.data} canApply={canApply} />;
}

function RunView({ run, canApply }: { run: BalanceUpload; canApply: boolean }) {
  const [filter, setFilter] = useState<RowFilter>("all");
  const apply = useApplyBalanceUpload();
  const { key, renew } = useIdempotencyKey();
  const applied = run.status === "applied";
  const rows = run.rows.filter((r) => filter === "all" || r.status === filter);
  const filters: Array<{ value: RowFilter; label: string; count: number }> = [
    { value: "all", label: "All rows", count: run.total_rows },
    { value: "ok", label: "Ready", count: run.ok_rows },
    { value: "error", label: "Errors", count: run.error_rows },
  ];

  return (
    <section aria-labelledby="run-heading" className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 id="run-heading" className="text-xl font-bold break-words">
            {run.file_name}
          </h2>
          <p className="mt-1 text-sm text-ink-subtle">
            Checked by {run.checked_by_name} on {formatDate(run.checked_at)}
            {run.sheet && ` · sheet ${run.sheet}`}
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

      {applied && (
        <p className="rounded-control bg-success-50 px-4 py-3 text-sm text-success" role="status">
          <Check aria-hidden className="mr-1 inline size-4" />
          {run.applied_rows ?? 0} {run.applied_rows === 1 ? "balance" : "balances"} recorded.
        </p>
      )}

      {run.columns.length > 0 && (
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
      )}

      <div role="group" aria-label="Show rows" className="flex flex-wrap gap-2">
        {filters.map((f) => (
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
            {f.label} <span className="font-bold">{f.count}</span>
          </button>
        ))}
      </div>

      {rows.length === 0 ? (
        <p className="text-sm text-ink-subtle">No rows here.</p>
      ) : (
        <ul className="divide-y divide-line rounded-card border border-line bg-white">
          {rows.map((r) => (
            <RowItem key={r.row} r={r} />
          ))}
        </ul>
      )}

      {!applied &&
        (canApply ? (
          <div className="flex flex-col items-end gap-2">
            {apply.error && (
              <ErrorNotice error={apply.error} friendly={CREDIT_ERROR} className="self-stretch" />
            )}
            <p className="text-sm text-ink-subtle">
              {run.ok_rows} {run.ok_rows === 1 ? "balance" : "balances"} will be recorded. Rows with
              errors are left out.
            </p>
            <button
              type="button"
              className="btn btn-primary"
              disabled={run.ok_rows === 0 || apply.isPending}
              onClick={() =>
                apply.mutate(
                  { id: run.id, key: key() },
                  {
                    onSuccess: renew,
                    onError: (err) => {
                      if (err.status >= 400 && err.status < 500) renew();
                    },
                  },
                )
              }
            >
              {apply.isPending ? <Spinner /> : <Check aria-hidden className="size-4" />} Record{" "}
              {run.ok_rows} {run.ok_rows === 1 ? "balance" : "balances"}
            </button>
          </div>
        ) : (
          <p className="text-sm text-ink-subtle">Finance applies this check.</p>
        ))}
    </section>
  );
}

function RowItem({ r }: { r: BalanceUploadRow }) {
  const figures = r.checked ?? r.values;
  const name = r.customer_name ?? r.values.customer_code ?? `Row ${r.row}`;
  return (
    <li className="flex flex-col gap-1.5 px-4 py-3" aria-label={`Row ${r.row}: ${name}`}>
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-xs text-ink-subtle">Row {r.row}</span>
        {r.customer_id ? (
          <Link
            to="/customers/$customerId"
            params={{ customerId: r.customer_id }}
            search={{ tab: "credit" }}
            className="font-semibold"
          >
            {r.customer_code} {r.customer_name}
          </Link>
        ) : (
          <span className="font-semibold text-ink">{r.values.customer_code ?? "No code"}</span>
        )}
        <span
          className={clsx(
            "chip px-2 py-0.5 text-xs",
            r.status === "ok" ? "bg-success-50 text-success" : "bg-danger-50 text-danger",
          )}
        >
          {r.status === "ok" ? "Ready" : "Error"}
        </span>
      </div>
      <p className="text-sm text-ink-subtle">
        {[
          figures.as_of && `as of ${figures.as_of}`,
          figures.balance && `balance ${plain(figures.balance)}`,
          ...BANDS.filter((b) => figures[b.key] && figures[b.key] !== "0.00").map(
            (b) => `${b.label} ${plain(figures[b.key])}`,
          ),
        ]
          .filter(Boolean)
          .join(" · ")}
      </p>
      {r.errors.length > 0 && (
        <ul className="list-disc pl-5 text-sm text-danger">
          {r.errors.map((e, i) => (
            <li key={i}>
              <span className="font-mono text-xs">{e.field}</span> {e.message}
            </li>
          ))}
        </ul>
      )}
    </li>
  );
}

function Runs({ current }: { current?: string }) {
  const runs = useBalanceUploads();
  return (
    <section aria-labelledby="runs-heading" className="glass flex flex-col gap-3 px-5 py-5 sm:px-7">
      <h2 id="runs-heading" className="flex items-center gap-2 text-xl font-bold">
        <History aria-hidden className="size-5 text-brand-600" /> Past uploads
      </h2>
      {runs.isPending ? (
        <Loading />
      ) : runs.error ? (
        <ErrorNotice error={runs.error} friendly={CREDIT_ERROR} />
      ) : runs.data.items.length === 0 ? (
        <p className="text-sm text-ink-subtle">No uploads yet.</p>
      ) : (
        <div className="overflow-x-auto rounded-card border border-line bg-white">
          <table className="w-full text-sm">
            <thead className="bg-surface text-left text-xs text-ink-subtle">
              <tr>
                <th className="px-3 py-2 font-semibold">File</th>
                <th className="px-3 py-2 font-semibold">Status</th>
                <th className="px-3 py-2 text-right font-semibold">Rows</th>
                <th className="px-3 py-2 text-right font-semibold">Recorded</th>
                <th className="px-3 py-2 font-semibold">Checked</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {runs.data.items.map((r) => (
                <tr key={r.id} className={clsx(r.id === current && "bg-brand-50")}>
                  <td className="px-3 py-2">
                    <Link to="/customers/credit/uploads" search={{ run: r.id }} className="link">
                      {r.file_name}
                    </Link>
                  </td>
                  <td className="px-3 py-2">{r.status === "applied" ? "Applied" : "Checked"}</td>
                  <td className="px-3 py-2 text-right">{r.total_rows}</td>
                  <td className="px-3 py-2 text-right">{r.applied_rows ?? "—"}</td>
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
