//! One import run (Appendix A.5 "Import: run detail" and "review queue"): progress,
//! the next step, what parsing found, background steps and the rows to review.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, ChevronLeft, ChevronRight, Info, ListChecks, Loader2 } from "lucide-react";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import type { CatalogueRecord } from "./api";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "./access";
import {
  useBatchStep,
  useDraftRun,
  useImportRows,
  useImportRun,
  useImportSteps,
  useParseRun,
  type ImportRun,
  type ImportStep,
} from "./importApi";
import { KIND_LABEL, recordCounts, RUN_STATUS_LABEL, STEP_LABEL } from "./importLabels";
import { collectionOf, formatDateTime, formatQty, humanize, reasonLabel } from "./labels";
import { Facts, Loading, NoAccess, ProductsShell } from "./ProductsShell";

const TEMPLATE_RUNNING: Record<ImportStep["step"], string> = {
  draft: "Creating the products.",
  submit: "Sending the products for approval.",
  approve: "Approving the products.",
  link: "Linking the suppliers.",
};

/** Whether a step has run to any effect: a review that left every record out, such as the
 *  drafter trying to approve their own, has not. */
function stepDone(steps: ImportStep[], kind: ImportStep["step"]): boolean {
  return steps.some(
    (s) =>
      s.step === kind &&
      s.status === "done" &&
      !(s.batch && s.batch.left_out.length > 0 && Object.keys(s.batch.reviewed).length === 0),
  );
}

export function ImportRunPage({
  runId,
  existing,
  reason,
}: {
  runId: string;
  existing?: boolean;
  reason?: string;
}) {
  const access = useCatalogueAccess();
  const run = useImportRun(runId);
  const crumbs = [
    { label: "Import", to: "/products/import" },
    { label: run.data?.file_name ?? "Run" },
  ];
  return (
    <ProductsShell tab="import" crumbs={crumbs}>
      {!(access.importStage || access.importApprove) ? (
        <NoAccess what="catalogue import" />
      ) : run.isPending ? (
        <Loading />
      ) : run.error ? (
        <ErrorNotice error={run.error} className="mx-auto max-w-xl" />
      ) : (
        <RunView run={run.data} existing={existing} reason={reason} />
      )}
    </ProductsShell>
  );
}

function RunView({
  run,
  existing,
  reason,
}: {
  run: ImportRun;
  existing?: boolean;
  reason?: string;
}) {
  const steps = useImportSteps(run.id);
  const done = (kind: ImportStep["step"]) => stepDone(steps.data ?? [], kind);
  const stages =
    run.kind === "product_template"
      ? [
          { label: "Uploaded", done: run.status !== "staged" },
          { label: "Created", done: run.status === "drafted" },
          { label: "Approved", done: done("approve") },
          { label: "Suppliers linked", done: done("link") },
        ]
      : [
          { label: "Uploaded", done: true },
          { label: "Read", done: run.status !== "staged" },
          { label: "Drafted", done: run.status === "drafted" },
          { label: "Submitted", done: done("submit") },
          { label: "Approved", done: done("approve") },
        ];
  return (
    <div className="mx-auto max-w-6xl space-y-6">
      {existing && (
        <p
          role="status"
          className="flex items-start gap-2 rounded-control bg-info-50 px-4 py-3 text-brand-700"
        >
          <Info aria-hidden className="mt-0.5 size-5 shrink-0" />
          This file was uploaded before, so this is its existing run. Nothing new was saved.
        </p>
      )}
      <section className="glass px-5 py-6 sm:px-8">
        <p className="text-sm font-bold tracking-wide text-brand-600 uppercase">
          {KIND_LABEL[run.kind]}
        </p>
        <h1 className="mt-1 text-2xl font-extrabold tracking-tight break-words sm:text-3xl">
          {run.file_name}
        </h1>
        <ol aria-label="Progress" className="mt-5 flex flex-wrap gap-2">
          {stages.map((s, i) => (
            <li
              key={s.label}
              className={clsx(
                "chip gap-1.5",
                s.done ? "bg-success-50 text-success" : "bg-white text-ink-subtle ring-1 ring-line",
              )}
            >
              {s.done ? <Check aria-hidden className="size-4" /> : <span aria-hidden>{i + 1}</span>}
              {s.label}
              <span className="sr-only">{s.done ? " (done)" : " (not yet)"}</span>
            </li>
          ))}
        </ol>
        <div className="mt-6">
          <Facts
            rows={[
              ["Rows", formatQty(run.row_count)],
              ["Status", RUN_STATUS_LABEL[run.status]],
              ["Uploaded", formatDateTime(run.created_at)],
              ["Columns", run.header.join(" · ")],
              [
                "File fingerprint",
                <span key="h" className="font-mono text-xs break-all">
                  {run.sha256}
                </span>,
              ],
            ]}
          />
        </div>
      </section>

      {run.kind === "product_template" ? (
        <TemplateNextStep run={run} steps={steps.data ?? []} ready={steps.isSuccess} />
      ) : (
        <NextStep run={run} steps={steps.data ?? []} />
      )}

      {run.parse_summary && <ParseSummary run={run} />}
      {run.draft_summary && <DraftSummary summary={run.draft_summary} />}
      {(steps.data?.length ?? 0) > 0 && <Steps steps={steps.data ?? []} />}
      <Rows key={reason ?? "all"} run={run} reason={reason} />
    </div>
  );
}

function NextStep({ run, steps }: { run: ImportRun; steps: ImportStep[] }) {
  const access = useCatalogueAccess();
  const parse = useParseRun(run);
  const draft = useDraftRun(run);
  const batch = useBatchStep(run.id);
  const idem = useIdempotencyKey();
  const [confirmDraft, setConfirmDraft] = useState(false);
  const queued = steps.find((s) => s.status === "queued");
  const ran = (kind: ImportStep["step"]) => stepDone(steps, kind);
  const error = parse.error ?? draft.error ?? batch.error;

  const runBatch = (step: ImportStep["step"] & ("submit" | "approve")) =>
    batch.mutate({ step, key: idem.key() }, { onSettled: () => idem.renew() });

  let body: React.ReactNode;
  if (queued) {
    body = (
      <p role="status" className="flex items-center gap-2 font-semibold text-ink">
        <Loader2 aria-hidden className="size-5 animate-spin text-brand-600" />
        {STEP_LABEL[queued.step]} is running in the background. This page updates when it&apos;s
        done.
      </p>
    );
  } else if (run.status !== "drafted") {
    const canDraft = run.status === "parsed" && access.importStage && access.draft;
    body = (
      <>
        <p className="font-semibold text-ink">
          {run.status === "staged"
            ? "Next: read the rows with the approved dosage-form mappings."
            : "Read again after approving more mappings, or make drafts from the rows that are ready."}
        </p>
        <div className="flex flex-col gap-2 sm:flex-row">
          {access.importStage && (
            <button
              type="button"
              className={run.status === "staged" ? "btn btn-primary" : "btn btn-outline"}
              disabled={parse.isPending}
              onClick={() => parse.mutate()}
            >
              {parse.isPending && <Spinner className="size-5" />}
              {run.status === "staged" ? "Read the rows" : "Read again"}
            </button>
          )}
          {canDraft && (
            <button type="button" className="btn btn-primary" onClick={() => setConfirmDraft(true)}>
              Make drafts
            </button>
          )}
        </div>
      </>
    );
  } else {
    body = (
      <>
        <p className="font-semibold text-ink">
          {!ran("submit")
            ? "Next: submit the drafts for review."
            : "Next: a second person approves the drafts. Records the drafter can't approve are left for someone else."}
        </p>
        <div className="flex flex-col gap-2 sm:flex-row">
          {access.draft && (
            <button
              type="button"
              className={ran("submit") ? "btn btn-outline" : "btn btn-primary"}
              disabled={batch.isPending}
              onClick={() => runBatch("submit")}
            >
              {ran("submit") ? "Submit again" : "Submit drafts for review"}
            </button>
          )}
          {access.approve && ran("submit") && (
            <button
              type="button"
              className="btn btn-primary"
              disabled={batch.isPending}
              onClick={() => runBatch("approve")}
            >
              Approve drafts
            </button>
          )}
        </div>
      </>
    );
  }

  return (
    <section aria-label="Next step" className="glass px-5 py-5 sm:px-8">
      <div className="flex flex-col gap-4 lg:flex-row lg:items-center lg:justify-between">
        {body}
      </div>
      {error && <ErrorNotice error={error} className="mt-4" />}
      <Dialog
        open={confirmDraft}
        onOpenChange={setConfirmDraft}
        title="Make drafts from this run?"
        description="Done once per run. Clean rows become catalogue drafts in your name (records the catalogue already has are linked instead). Rows still in review are left out; after this the run can't be read again."
      >
        <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={() => setConfirmDraft(false)}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={draft.isPending}
            onClick={() => draft.mutate(undefined, { onSettled: () => setConfirmDraft(false) })}
          >
            {draft.isPending && <Spinner className="size-5" />} Make drafts
          </button>
        </div>
      </Dialog>
    </section>
  );
}

/** A template goes on by itself after each press: creating also sends the products for
 *  approval, and approving also links the suppliers. The single steps are offered only when
 *  that did not happen. */
function TemplateNextStep({
  run,
  steps,
  ready,
}: {
  run: ImportRun;
  steps: ImportStep[];
  ready: boolean;
}) {
  const access = useCatalogueAccess();
  const me = useCurrentMe();
  const parse = useParseRun(run);
  const draft = useDraftRun(run);
  const batch = useBatchStep(run.id);
  const idem = useIdempotencyKey();
  const error = parse.error ?? draft.error ?? batch.error;
  const queued = steps.find((s) => s.status === "queued");
  const busy = parse.isPending || draft.isPending || batch.isPending;
  const runBatch = (step: "submit" | "approve" | "link") =>
    batch.mutate({ step, key: idem.key() }, { onSettled: () => idem.renew() });

  const found = run.parse_summary?.candidates ?? 0;
  const toFix = run.parse_summary?.in_review ?? 0;
  const unmapped = (run.parse_summary?.unmapped_forms.length ?? 0) > 0;
  const made = Object.keys(run.draft_summary?.created ?? {}).length > 0;
  const submitted = stepDone(steps, "submit");
  const approved = stepDone(steps, "approve");
  const leftOut = steps.find((s) => s.step === "approve" && s.batch)?.batch?.left_out.length ?? 0;
  const linked = stepDone(steps, "link");
  // Whoever created the products never approves them.
  const mine = steps.some((s) => s.step === "draft" && s.requested_by === me.user_id);
  const count = (n: number) => `${formatQty(n)} ${n === 1 ? "product" : "products"}`;

  let text: string;
  let buttons: React.ReactNode = null;
  if (queued) {
    text = `${TEMPLATE_RUNNING[queued.step]} This page updates when it's done.`;
  } else if (run.status === "staged") {
    text = "The rows were not checked yet.";
    buttons = access.importStage && (
      <button
        type="button"
        className="btn btn-primary"
        disabled={busy}
        onClick={() => parse.mutate()}
      >
        Check the rows
      </button>
    );
  } else if (run.status === "parsed") {
    text =
      found === 0
        ? "No row is ready. Fix the rows below in your file and upload it again."
        : toFix === 0
          ? "Every row is ready."
          : `${formatQty(found)} ready. ${formatQty(toFix)} not: fix them in your file and upload it again, now or later. Nothing is created twice.`;
    buttons = (
      <>
        {access.importStage && unmapped && (
          <button
            type="button"
            className="btn btn-outline"
            disabled={busy}
            onClick={() => parse.mutate()}
          >
            Check again
          </button>
        )}
        {access.importStage && access.draft && found > 0 && (
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy}
            onClick={() => draft.mutate()}
          >
            {draft.isPending && <Spinner className="size-5" />} Create {count(found)}
          </button>
        )}
      </>
    );
  } else if (!ready) {
    text = "Loading…";
  } else if (made && !submitted) {
    text = "The products were created but not sent for approval.";
    buttons = access.importStage && access.draft && (
      <button
        type="button"
        className="btn btn-primary"
        disabled={busy}
        onClick={() => runBatch("submit")}
      >
        Send for approval
      </button>
    );
  } else {
    const mayApprove = access.approve && access.importApprove && !mine;
    const waiting = made && (!approved || leftOut > 0);
    const mayLink = (approved || !made) && access.importStage && access.supplierManage;
    text = !made
      ? "Every ready row was in Medina already. Nothing new to approve."
      : !approved
        ? mayApprove
          ? "Check the rows below, then approve. Their suppliers are linked at the same time."
          : "Waiting for a second person to approve. You can't approve products you created."
        : leftOut > 0
          ? "Approved, but for the records left out below."
          : linked
            ? "Done. The products are approved and linked to their suppliers."
            : "Approved. Someone who manages suppliers links them next.";
    if (made && !approved && !mayApprove && !mine) text = "Waiting for a second person to approve.";
    buttons = (
      <>
        {mayLink && (
          <button
            type="button"
            className={waiting && mayApprove ? "btn btn-outline" : "btn btn-primary"}
            disabled={busy}
            onClick={() => runBatch("link")}
          >
            {linked ? "Link suppliers again" : "Link suppliers"}
          </button>
        )}
        {waiting && mayApprove && (
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy}
            onClick={() => runBatch("approve")}
          >
            {approved ? "Approve the rest" : "Approve"}
          </button>
        )}
      </>
    );
  }

  return (
    <section aria-label="Next step" className="glass px-5 py-5 sm:px-8">
      <div className="flex flex-col gap-4 lg:flex-row lg:items-center lg:justify-between">
        <p
          role={queued ? "status" : undefined}
          className="flex items-center gap-2 font-semibold text-ink"
        >
          {queued && (
            <Loader2 aria-hidden className="size-5 shrink-0 animate-spin text-brand-600" />
          )}
          {text}
        </p>
        {buttons && <div className="flex shrink-0 flex-col gap-2 sm:flex-row">{buttons}</div>}
      </div>
      {error && <ErrorNotice error={error} className="mt-4" />}
    </section>
  );
}

function ParseSummary({ run }: { run: ImportRun }) {
  const s = run.parse_summary!;
  const navigate = useNavigate();
  const reasons = Object.entries(s.reasons).sort((a, b) => b[1] - a[1]);
  return (
    <section aria-labelledby="parse-heading" className="glass px-5 py-6 sm:px-8">
      <h2 id="parse-heading" className="text-xl font-bold">
        What reading found
      </h2>
      <dl className="mt-4 grid grid-cols-2 gap-3 sm:max-w-md">
        <div className="rounded-control bg-success-50 px-4 py-3">
          <dt className="text-sm font-semibold text-success">Ready</dt>
          <dd className="text-2xl font-extrabold text-success">{formatQty(s.candidates)}</dd>
        </div>
        <div className="rounded-control bg-warning-50 px-4 py-3">
          <dt className="text-sm font-semibold text-warning">In review</dt>
          <dd className="text-2xl font-extrabold text-warning">{formatQty(s.in_review)}</dd>
        </div>
      </dl>
      {reasons.length > 0 && (
        <>
          <h3 className="mt-6 text-sm font-bold tracking-wide text-ink-subtle uppercase">
            Why rows are in review
          </h3>
          <ul className="mt-2 flex flex-wrap gap-2">
            {reasons.map(([code, n]) => (
              <li key={code}>
                <button
                  type="button"
                  className="chip border border-line bg-white hover:border-brand-400"
                  onClick={() =>
                    void navigate({
                      to: "/products/import/$runId",
                      params: { runId: run.id },
                      search: { reason: code },
                      hash: "rows",
                    })
                  }
                >
                  {reasonLabel(code)} <span className="text-ink">{formatQty(n)}</span>
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
      {s.unmapped_forms.length > 0 && (
        <>
          <h3 className="mt-6 text-sm font-bold tracking-wide text-ink-subtle uppercase">
            Dosage forms to map next
          </h3>
          <ul className="mt-2 divide-y divide-line rounded-control border border-line bg-white/70">
            {s.unmapped_forms.slice(0, 15).map((f) => (
              <li key={f.wording} className="flex items-center justify-between gap-3 px-3 py-2">
                <span>
                  <span className="font-semibold text-ink">“{f.wording}”</span> ·{" "}
                  {formatQty(f.rows)} rows
                </span>
                <Link
                  to="/products/import/mappings"
                  search={{ wording: f.wording }}
                  className="btn btn-ghost min-h-10 px-3 text-sm"
                >
                  Map it
                </Link>
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}

function DraftSummary({ summary }: { summary: NonNullable<ImportRun["draft_summary"]> }) {
  return (
    <section aria-labelledby="draft-heading" className="glass px-5 py-6 sm:px-8">
      <h2 id="draft-heading" className="text-xl font-bold">
        Drafts made
      </h2>
      <div className="mt-4">
        <Facts
          rows={[
            ["Rows drafted", formatQty(summary.drafted)],
            ["Rows linked to existing records", formatQty(summary.linked)],
            ["Rows left in review", formatQty(summary.in_review)],
            ["New drafts", recordCounts(summary.created, "None")],
          ]}
        />
      </div>
    </section>
  );
}

function Steps({ steps }: { steps: ImportStep[] }) {
  return (
    <section aria-labelledby="steps-heading" className="glass px-5 py-6 sm:px-8">
      <h2 id="steps-heading" className="flex items-center gap-2 text-xl font-bold">
        <ListChecks aria-hidden className="size-5" /> Background steps
      </h2>
      <ol className="mt-4 space-y-4">
        {steps.map((s) => (
          <li key={s.id} className="rounded-control border border-line bg-white/70 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="font-semibold text-ink">{STEP_LABEL[s.step]}</p>
              <span
                className={clsx(
                  "chip px-2.5 py-0.5 text-xs",
                  s.status === "done"
                    ? "bg-success-50 text-success"
                    : s.status === "failed"
                      ? "bg-danger-50 text-danger"
                      : "bg-warning-50 text-warning",
                )}
              >
                {s.status === "queued" ? "Running" : humanize(s.status)}
              </span>
            </div>
            <p className="text-sm">
              Asked {formatDateTime(s.requested_at)}
              {s.finished_at && ` · finished ${formatDateTime(s.finished_at)}`}
            </p>
            {s.error && (
              <p className="mt-2 text-sm text-danger">
                {s.error.code}: {s.error.message}
              </p>
            )}
            {s.batch && (
              <div className="mt-2 text-sm">
                <p>
                  {recordCounts(s.batch.reviewed, "Nothing new")}{" "}
                  {s.batch.action === "submit" ? "submitted" : "approved"}
                  {s.batch.already > 0 && `; ${formatQty(s.batch.already)} already past this step`}.
                </p>
                {s.batch.left_out.length > 0 && (
                  <details className="mt-2">
                    <summary className="cursor-pointer font-semibold text-warning">
                      {formatQty(s.batch.left_out.length)} left out: settle them and run the step
                      again
                    </summary>
                    <ul className="mt-2 space-y-1">
                      {s.batch.left_out.slice(0, 50).map((l) => (
                        <li key={l.record_id}>
                          <Link
                            to="/products/catalogue/$collection/$recordId"
                            params={{
                              collection: collectionOf(l.entity as CatalogueRecord["entity"]),
                              recordId: l.record_id,
                            }}
                            className="link"
                          >
                            {humanize(l.entity)}
                          </Link>{" "}
                          · {l.code}: {l.message}
                        </li>
                      ))}
                    </ul>
                  </details>
                )}
              </div>
            )}
            {s.link_summary && <Linked summary={s.link_summary} />}
            {s.draft_summary && (
              <p className="mt-2 text-sm">
                {formatQty(s.draft_summary.drafted)} rows drafted,{" "}
                {formatQty(s.draft_summary.linked)} linked, {formatQty(s.draft_summary.in_review)}{" "}
                left in review.
              </p>
            )}
          </li>
        ))}
      </ol>
    </section>
  );
}

function Linked({ summary }: { summary: NonNullable<ImportStep["link_summary"]> }) {
  const left = summary.not_linked;
  return (
    <div className="mt-2 text-sm">
      <p>
        {formatQty(summary.linked)} {summary.linked === 1 ? "item" : "items"} linked to a supplier
        {summary.already > 0 && `; ${formatQty(summary.already)} linked before`}
        {summary.without_supplier > 0 &&
          `; ${formatQty(summary.without_supplier)} with no supplier in the file`}
        .
      </p>
      {left.length > 0 && (
        <details className="mt-2">
          <summary className="cursor-pointer font-semibold text-warning">
            {formatQty(left.length)} not linked: settle them and link again
          </summary>
          <ul className="mt-2 space-y-1">
            {left.slice(0, 50).map((l) => (
              <li key={l.row_number}>
                Row {l.line}, {l.code} · “{l.supplier}”: {l.message}
              </li>
            ))}
            {left.length > 50 && <li>…and {formatQty(left.length - 50)} more.</li>}
          </ul>
        </details>
      )}
    </div>
  );
}

function Rows({ run, reason }: { run: ImportRun; reason?: string }) {
  const navigate = useNavigate();
  const [pages, setPages] = useState<Array<number | undefined>>([undefined]);
  const after = pages[pages.length - 1];
  const rows = useImportRows(run.id, reason, after);
  const reasons = Object.keys(run.parse_summary?.reasons ?? {});
  const setReason = (r: string) => {
    void navigate({
      to: "/products/import/$runId",
      params: { runId: run.id },
      search: r ? { reason: r } : {},
      replace: true,
    });
  };
  return (
    <section id="rows" aria-labelledby="rows-heading" className="glass px-5 py-6 sm:px-8">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <h2 id="rows-heading" className="text-xl font-bold">
          Rows
        </h2>
        {reasons.length > 0 && (
          <label className="flex items-center gap-2 text-sm font-semibold text-ink">
            Show
            <select
              aria-label="Filter rows by review reason"
              className="min-h-10 rounded-control border border-line bg-white px-3"
              value={reason ?? ""}
              onChange={(e) => setReason(e.target.value)}
            >
              <option value="">All rows</option>
              {reasons.map((r) => (
                <option key={r} value={r}>
                  {reasonLabel(r)}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      {rows.isPending ? (
        <Loading />
      ) : rows.error ? (
        <ErrorNotice error={rows.error} className="mt-4" />
      ) : (
        <>
          <div className="mt-4 overflow-x-auto rounded-control border border-line bg-white/70">
            <table className="w-full min-w-[44rem] text-sm">
              <caption className="sr-only">Rows of {run.file_name}</caption>
              <thead className="text-left text-xs tracking-wide text-ink-subtle uppercase">
                <tr>
                  <th className="px-3 py-2">Row</th>
                  {run.header.map((h) => (
                    <th key={h} className="px-3 py-2">
                      {h}
                    </th>
                  ))}
                  <th className="px-3 py-2">Result</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {rows.data.items.map((r) => (
                  <tr key={r.row_number}>
                    {/* A template's rows are told by their row in the sheet. */}
                    <td className="px-3 py-2 text-ink-subtle">
                      {run.kind === "product_template" ? r.line : r.row_number}
                    </td>
                    {run.header.map((h, i) => (
                      <td key={h} className="px-3 py-2 text-ink">
                        {r.cells[i] ?? ""}
                      </td>
                    ))}
                    <td className="px-3 py-2">
                      {!r.parsed ? (
                        <span className="text-ink-subtle">Not read yet</span>
                      ) : r.reasons.length === 0 ? (
                        <span className="chip bg-success-50 px-2 py-0.5 text-xs text-success">
                          Ready
                        </span>
                      ) : (
                        <span className="flex flex-wrap gap-1">
                          {r.reasons.map((code) => (
                            <span
                              key={code}
                              className="chip bg-warning-50 px-2 py-0.5 text-xs text-warning"
                            >
                              {reasonLabel(code)}
                            </span>
                          ))}
                        </span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {rows.data.items.length === 0 && <p className="mt-3 text-sm">No rows here.</p>}
          <div className="mt-3 flex justify-between gap-2">
            <button
              type="button"
              className="btn btn-outline"
              disabled={pages.length === 1}
              onClick={() => setPages((p) => p.slice(0, -1))}
            >
              <ChevronLeft aria-hidden className="size-5" /> Previous
            </button>
            <button
              type="button"
              className="btn btn-outline"
              disabled={rows.data.next_after == null}
              onClick={() => setPages((p) => [...p, rows.data.next_after ?? undefined])}
            >
              Next <ChevronRight aria-hidden className="size-5" />
            </button>
          </div>
        </>
      )}
    </section>
  );
}
