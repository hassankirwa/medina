//! Finance → Payments → Opening invoices (plan `finance` phases 5.1, 5.3; BD-59): bring in the
//! invoices still open in the old system, so payments match them from day one. Finance
//! uploads the file (Medina's template, or the old system's export with common column names)
//! and reads every row's check; the director approves it or sends it back with a reason, never
//! whoever checked it; finance applies the approved file, never whoever approved it: one
//! opening invoice per ready row. A file is applied once and an invoice number brought in once.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, CheckCircle2, Download, FileUp, History, Undo2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { formatDate } from "../../products/stockLabels";
import { amount, financeSettingsAccess } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { ReceiptsNav } from "./parts";
import { PAYMENT_ERROR } from "./payments";
import {
  useCheckOpeningImport,
  useDownloadOpeningTemplate,
  useOpeningImport,
  useOpeningImports,
  useStepOpeningImport,
  type OpeningImport,
  type OpeningRow,
  type OpeningStatus,
  type OpeningStep,
} from "./paymentsApi";

export interface OpeningSearch {
  file?: string;
}

const STATUS_LABEL: Record<OpeningStatus, string> = {
  checked: "Waiting for approval",
  approved: "Approved, not applied",
  applied: "Applied",
  rejected: "Sent back",
};

const STATUS_TONE: Record<OpeningStatus, string> = {
  checked: "bg-warning-50 text-warning",
  approved: "bg-info-50 text-brand-700",
  applied: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
};

type RowFilter = "all" | "ok" | "error";

export function OpeningInvoicesPage({ file }: OpeningSearch) {
  const access = financeSettingsAccess(useCurrentMe());
  return (
    <FinanceShell
      tab="payments"
      crumbs={[{ label: "Payments", to: "/finance/payments" }, { label: "Opening invoices" }]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <ReceiptsNav current="opening" />
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Opening invoices</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            The invoices customers still owe in the old system, brought in once so payments can be
            matched to them. Finance checks the file, the director approves it, and finance applies
            it. Nothing is posted before then.
          </p>
        </header>
        {access.manage && <Upload />}
        {file && <FileView id={file} />}
        <Files current={file} />
      </div>
    </FinanceShell>
  );
}

function Upload() {
  const navigate = useNavigate();
  const template = useDownloadOpeningTemplate();
  const check = useCheckOpeningImport();
  const [picked, setPicked] = useState<File | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!picked) return;
    check.mutate(picked, {
      onSuccess: (f) => void navigate({ to: "/finance/opening-invoices", search: { file: f.id } }),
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
            Check a file
          </h2>
          <p className="mt-1 text-sm text-ink-subtle">
            Excel or CSV, one row per open invoice: customer code, invoice number, invoice date, due
            date (blank: from the customer's terms), amount still owed, and branch code (blank: the
            customer's home branch).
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
          <span className="mb-1.5 block text-sm font-semibold text-ink">Open invoices file</span>
          <input
            type="file"
            accept=".xlsx,.xls,.csv"
            className="min-h-11 w-full min-w-0 rounded-control border border-dashed border-brand-300 bg-white/80 px-3 py-2 text-sm file:mr-3 file:rounded-full file:border-0 file:bg-brand-50 file:px-3 file:py-1.5 file:font-semibold file:text-brand-700"
            onChange={(e) => {
              setPicked(e.target.files?.[0] ?? null);
              check.reset();
            }}
          />
        </label>
        <button type="submit" className="btn btn-primary" disabled={!picked || check.isPending}>
          {check.isPending ? <Spinner /> : <FileUp aria-hidden className="size-4" />} Check file
        </button>
      </form>
      {check.error && <ErrorNotice error={check.error} friendly={PAYMENT_ERROR} />}
    </section>
  );
}

function FileView({ id }: { id: string }) {
  const file = useOpeningImport(id);
  if (file.isPending) return <Loading />;
  if (file.error) return <ErrorNotice error={file.error} friendly={PAYMENT_ERROR} />;
  return <FileDetail key={file.data.version} file={file.data} />;
}

function FileDetail({ file: f }: { file: OpeningImport }) {
  const [filter, setFilter] = useState<RowFilter>("all");
  const rows = f.rows.filter((r) => filter === "all" || r.status === filter);
  const filters: Array<{ value: RowFilter; label: string; count: number }> = [
    { value: "all", label: "All rows", count: f.total_rows },
    { value: "ok", label: "Ready", count: f.ok_rows },
    { value: "error", label: "Errors", count: f.error_rows },
  ];
  return (
    <section aria-labelledby="file-heading" className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 id="file-heading" className="text-xl font-bold break-words">
            {f.file_name}
          </h2>
          <p className="mt-1 text-sm text-ink-subtle">
            Checked by {f.checked_by_name}, {formatDateTime(f.checked_at)}
            {f.sheet && ` · sheet ${f.sheet}`}
          </p>
        </div>
        <Pill tone={STATUS_TONE[f.status]}>{STATUS_LABEL[f.status]}</Pill>
      </div>

      <dl className="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[minmax(10rem,auto)_1fr]">
        <dt className="text-ink-subtle">Ready rows</dt>
        <dd className="font-semibold">
          {f.ok_rows} of {f.total_rows} · KES {amount(f.total)}
        </dd>
        {f.approved_by_name && (
          <>
            <dt className="text-ink-subtle">Approved by</dt>
            <dd className="font-semibold">
              {f.approved_by_name}
              {f.approved_at && `, ${formatDateTime(f.approved_at)}`}
            </dd>
          </>
        )}
        {f.rejected_by_name && (
          <>
            <dt className="text-ink-subtle">Sent back by</dt>
            <dd className="font-semibold">
              {f.rejected_by_name}
              {f.rejected_at && `, ${formatDateTime(f.rejected_at)}`}
            </dd>
          </>
        )}
        {f.decision_comment && (
          <>
            <dt className="text-ink-subtle">{f.status === "rejected" ? "Why" : "Comment"}</dt>
            <dd>{f.decision_comment}</dd>
          </>
        )}
        {f.applied_by_name && (
          <>
            <dt className="text-ink-subtle">Applied by</dt>
            <dd className="font-semibold">
              {f.applied_by_name}
              {f.applied_at && `, ${formatDateTime(f.applied_at)}`}
            </dd>
          </>
        )}
      </dl>

      {f.status === "applied" && (
        <p role="status" className="rounded-control bg-success-50 px-4 py-3 text-sm text-success">
          <CheckCircle2 aria-hidden className="mr-1 inline size-4" />
          {f.applied_rows ?? 0} {f.applied_rows === 1 ? "invoice" : "invoices"} brought in. They
          show in the customers' balances and can be matched to payments.
        </p>
      )}

      {f.columns.length > 0 && (
        <details className="text-sm">
          <summary className="cursor-pointer font-semibold text-ink">
            Columns read ({f.columns.filter((c) => c.field).length} of {f.columns.length})
          </summary>
          <ul className="mt-2 flex flex-wrap gap-2">
            {f.columns.map((c) => (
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
        {filters.map((x) => (
          <button
            key={x.value}
            type="button"
            aria-pressed={filter === x.value}
            onClick={() => setFilter(x.value)}
            className={clsx(
              "chip border px-2.5 py-1",
              filter === x.value
                ? "border-brand-600 bg-brand-50 text-brand-700"
                : "border-line bg-white text-ink",
            )}
          >
            {x.label} <span className="font-bold">{x.count}</span>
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

      <NextStep file={f} />
    </section>
  );
}

function RowItem({ r }: { r: OpeningRow }) {
  const c = r.checked;
  const number = c?.invoice_number ?? r.values.invoice_number ?? "No number";
  return (
    <li className="flex flex-col gap-1.5 px-4 py-3" aria-label={`Row ${r.row}: ${number}`}>
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-xs text-ink-subtle">Row {r.row}</span>
        <span className="font-semibold">{number}</span>
        {r.customer_id ? (
          <Link
            to="/customers/$customerId"
            params={{ customerId: r.customer_id }}
            className="text-sm"
          >
            {r.customer_code} {r.customer_name}
          </Link>
        ) : (
          <span className="text-sm text-ink">{r.values.customer_code ?? "No customer code"}</span>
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
        {c
          ? `${formatDate(c.invoice_date)} · due ${formatDate(c.due_date)} · KES ${amount(c.amount)} · ${c.branch_name}`
          : [
              r.values.invoice_date,
              r.values.due_date && `due ${r.values.due_date}`,
              r.values.amount_owed && `owed ${r.values.amount_owed}`,
              r.values.branch_code,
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

/** The step this person may take now: decide (director), apply (finance), or who is next. */
function NextStep({ file: f }: { file: OpeningImport }) {
  const me = useCurrentMe();
  const access = financeSettingsAccess(me);
  const step = useStepOpeningImport();
  const keys = {
    approve: useIdempotencyKey(),
    reject: useIdempotencyKey(),
    apply: useIdempotencyKey(),
  };
  const [comment, setComment] = useState("");
  const [missing, setMissing] = useState(false);
  const mineChecked = f.checked_by_id === me.user_id;
  const mineApproved = f.approved_by_id === me.user_id;

  const take = (s: OpeningStep) => {
    if (s === "reject" && !comment.trim()) {
      setMissing(true);
      return;
    }
    const k = keys[s];
    step.mutate(
      { id: f.id, step: s, expected_version: f.version, comment, key: k.key() },
      {
        onSuccess: () => k.renew(),
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) k.renew();
        },
      },
    );
  };
  const busy = (s: OpeningStep) => step.isPending && step.variables?.step === s;
  const error = step.error && <ErrorNotice error={step.error} friendly={PAYMENT_ERROR} />;

  if (f.status === "checked") {
    if (!access.approve)
      return (
        <p className="text-sm text-ink-subtle">
          Waiting for the director to approve or send it back.
        </p>
      );
    if (mineChecked)
      return (
        <p className="text-sm text-ink-subtle">
          You checked this file. Someone else with finance approval decides it.
        </p>
      );
    return (
      <div
        aria-label="Decision"
        role="region"
        className="flex flex-col gap-3 rounded-control border border-line bg-white/70 px-4 py-4"
      >
        <p className="font-semibold">
          Approve bringing in {f.ok_rows} {f.ok_rows === 1 ? "invoice" : "invoices"} (KES{" "}
          {amount(f.total)})? Rows with errors are left out.
        </p>
        <Field
          label="Comment"
          hint="Required to send it back"
          error={missing ? "Say why you send it back." : undefined}
        >
          {(p) => (
            <textarea
              {...p}
              rows={2}
              maxLength={500}
              className={inputClass}
              value={comment}
              onChange={(e) => {
                setComment(e.target.value);
                setMissing(false);
              }}
            />
          )}
        </Field>
        {error}
        <div className="flex flex-wrap justify-end gap-2">
          <button
            type="button"
            className="btn btn-outline"
            disabled={step.isPending}
            onClick={() => take("reject")}
          >
            {busy("reject") ? <Spinner /> : <Undo2 aria-hidden className="size-4" />} Send back
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={step.isPending || f.ok_rows === 0}
            onClick={() => take("approve")}
          >
            {busy("approve") ? <Spinner /> : <Check aria-hidden className="size-4" />} Approve
          </button>
        </div>
      </div>
    );
  }
  if (f.status === "approved") {
    if (!access.manage)
      return <p className="text-sm text-ink-subtle">Approved. Finance applies it.</p>;
    if (mineApproved)
      return (
        <p className="text-sm text-ink-subtle">
          You approved this file. Someone else in finance applies it.
        </p>
      );
    return (
      <div className="flex flex-col items-end gap-2">
        {error}
        <p className="text-sm text-ink-subtle">
          {f.ok_rows} {f.ok_rows === 1 ? "invoice" : "invoices"} will be posted to the Adjustments
          journal, each on its own date. Rows with errors are left out.
        </p>
        <button
          type="button"
          className="btn btn-primary"
          disabled={step.isPending}
          onClick={() => take("apply")}
        >
          {busy("apply") ? <Spinner /> : <Check aria-hidden className="size-4" />} Bring in{" "}
          {f.ok_rows} {f.ok_rows === 1 ? "invoice" : "invoices"}
        </button>
      </div>
    );
  }
  if (f.status === "rejected")
    return (
      <p className="text-sm text-ink-subtle">Sent back. Correct the file and check it again.</p>
    );
  return null;
}

function Files({ current }: { current?: string }) {
  const files = useOpeningImports();
  return (
    <section
      aria-labelledby="files-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="files-heading" className="flex items-center gap-2 text-xl font-bold">
        <History aria-hidden className="size-5 text-brand-600" /> Files
      </h2>
      {files.isPending ? (
        <Loading />
      ) : files.error ? (
        <ErrorNotice error={files.error} friendly={PAYMENT_ERROR} />
      ) : files.data.items.length === 0 ? (
        <p className="text-sm text-ink-subtle">No files checked yet.</p>
      ) : (
        <div className="overflow-x-auto rounded-card border border-line bg-white">
          <table className="w-full min-w-[40rem] text-sm">
            <caption className="sr-only">Opening invoice files, newest first</caption>
            <thead className="bg-surface text-left text-xs text-ink-subtle">
              <tr>
                <th className="px-3 py-2 font-semibold">File</th>
                <th className="px-3 py-2 font-semibold">Status</th>
                <th className="px-3 py-2 text-right font-semibold">Ready rows</th>
                <th className="px-3 py-2 text-right font-semibold">Total (KES)</th>
                <th className="px-3 py-2 font-semibold">Checked</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {files.data.items.map((f) => (
                <tr key={f.id} className={clsx(f.id === current && "bg-brand-50")}>
                  <td className="px-3 py-2">
                    <Link
                      to="/finance/opening-invoices"
                      search={{ file: f.id }}
                      className="font-semibold"
                    >
                      {f.file_name}
                    </Link>
                  </td>
                  <td className="px-3 py-2">
                    <Pill tone={STATUS_TONE[f.status]}>{STATUS_LABEL[f.status]}</Pill>
                  </td>
                  <td className="px-3 py-2 text-right tabular-nums">
                    {f.ok_rows} of {f.total_rows}
                  </td>
                  <td className="px-3 py-2 text-right tabular-nums">{amount(f.total)}</td>
                  <td className="px-3 py-2 whitespace-nowrap">
                    {f.checked_by_name} · {formatDate(f.checked_at)}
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
