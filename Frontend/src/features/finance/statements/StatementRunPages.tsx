//! Finance → Statements → Statement runs (finance gaps G2; design F9r). Finance picks the
//! customers who owe (all, or only those past due; one home branch or all) on an as-of date;
//! the run lists each with what they owed, and from there each statement is opened, printed,
//! emailed or sent on WhatsApp to the accounts contact, then marked sent. The pack prints one
//! A4 statement per customer. No email service yet: links open the person's own mail and
//! WhatsApp; "Mark sent" records it.

import { Link, useNavigate } from "@tanstack/react-router";
import { Check, Download, Mail, MessageCircle, Printer } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { formatDate, localToday } from "../../products/stockLabels";
import { amount, financeAccess } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { StatementSheet } from "./StatementPrintPage";
import { RUN_ERROR, STATEMENT_ERROR, runMailTo, runText, whatsAppTo } from "./statement";
import {
  useCreateRun,
  useMarkSent,
  useRunStatements,
  useStatementRun,
  useStatementRuns,
  type RunCustomer,
  type SentVia,
  type StatementRun,
} from "./statementRunsApi";
import { useReceivablesAgeing } from "./statementsApi";

const VIA_LABEL: Record<SentVia, string> = {
  email: "Email",
  whatsapp: "WhatsApp",
  print: "Printed",
  other: "Other",
};

export function StatementRunsPage() {
  const access = financeAccess(useCurrentMe());
  const runs = useStatementRuns(access.read);
  return (
    <FinanceShell tab="statements" crumbs={[{ label: "Statement runs" }]}>
      {!access.read ? (
        <NoAccess what="Finance" />
      ) : (
        <div className="mx-auto flex max-w-6xl flex-col gap-5">
          <header>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Statement runs</h1>
            <p className="mt-1 text-ink-subtle">
              Pick the customers who owe, then open, print or send each statement and mark it sent.
            </p>
          </header>
          {access.manage && <NewRun />}
          <section aria-labelledby="runs-heading" className="glass flex flex-col gap-3 px-5 py-5">
            <h2 id="runs-heading" className="text-xl font-bold">
              Runs
            </h2>
            {runs.isPending ? (
              <Loading />
            ) : runs.error ? (
              <ErrorNotice error={runs.error} friendly={RUN_ERROR} />
            ) : (runs.data?.items ?? []).length === 0 ? (
              <p className="text-ink-subtle">No statement runs yet.</p>
            ) : (
              <ul className="flex flex-col divide-y divide-line" aria-label="Statement runs">
                {runs.data!.items.map((r) => (
                  <li
                    key={r.id}
                    className="flex flex-wrap items-baseline justify-between gap-2 py-3"
                  >
                    <Link
                      to="/finance/statements/runs/$runId"
                      params={{ runId: r.id }}
                      className="font-semibold"
                    >
                      {r.code}
                    </Link>
                    <span className="text-sm text-ink-subtle">
                      {formatDate(r.period_from)} – {formatDate(r.as_of)} ·{" "}
                      {r.branch_name ?? "All branches"}
                      {r.overdue_only ? " · overdue only" : ""} · {r.created_by_name}
                    </span>
                    <span className="text-sm tabular-nums">
                      {r.sent_count} of {r.customer_count} sent · KES {amount(r.total)}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>
      )}
    </FinanceShell>
  );
}

function NewRun() {
  const today = localToday();
  const navigate = useNavigate();
  const create = useCreateRun();
  const intent = useIdempotencyKey();
  const ageing = useReceivablesAgeing(undefined);
  const branches = [
    ...new Map(
      (ageing.data?.rows ?? [])
        .filter((r) => r.home_branch_id)
        .map((r) => [r.home_branch_id!, r.home_branch_name ?? r.home_branch_id!] as const),
    ),
  ];
  const [branch, setBranch] = useState("");
  const [overdueOnly, setOverdueOnly] = useState(false);
  const [asOf, setAsOf] = useState(today);
  const [from, setFrom] = useState(`${today.slice(0, 8)}01`);
  const change =
    <T,>(set: (v: T) => void) =>
    (v: T) => {
      set(v);
      intent.renew();
    };
  return (
    <section aria-labelledby="new-run-heading" className="glass flex flex-col gap-4 px-5 py-5">
      <h2 id="new-run-heading" className="text-xl font-bold">
        New run
      </h2>
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate(
            {
              key: intent.key(),
              body: {
                branch_id: branch || null,
                overdue_only: overdueOnly,
                period_from: from || null,
                as_of: asOf || null,
              },
            },
            {
              onSuccess: (run) => {
                intent.renew();
                void navigate({ to: "/finance/statements/runs/$runId", params: { runId: run.id } });
              },
              onError: (err) => {
                if (err.status >= 400 && err.status < 500) intent.renew();
              },
            },
          );
        }}
      >
        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          <SelectField
            label="Home branch"
            value={branch}
            placeholder="All branches"
            options={branches.map(([value, label]) => ({ value, label }))}
            onChange={change(setBranch)}
          />
          <Field label="Statements from">
            {(p) => (
              <input
                {...p}
                type="date"
                className={inputClass}
                value={from}
                max={asOf}
                onChange={(e) => change(setFrom)(e.target.value)}
              />
            )}
          </Field>
          <Field label="As of">
            {(p) => (
              <input
                {...p}
                type="date"
                className={inputClass}
                value={asOf}
                max={today}
                onChange={(e) => change(setAsOf)(e.target.value)}
              />
            )}
          </Field>
          <label className="flex items-center gap-2 self-end pb-2 text-sm font-semibold">
            <input
              type="checkbox"
              checked={overdueOnly}
              onChange={(e) => change(setOverdueOnly)(e.target.checked)}
            />
            Only customers with something overdue
          </label>
        </div>
        {create.error && <ErrorNotice error={create.error} friendly={RUN_ERROR} />}
        <div>
          <button type="submit" className="btn btn-primary" disabled={create.isPending}>
            {create.isPending ? <Spinner /> : <Check aria-hidden className="size-4" />} Pick
            customers
          </button>
        </div>
      </form>
    </section>
  );
}

export function StatementRunPage({ runId }: { runId: string }) {
  const access = financeAccess(useCurrentMe());
  const run = useStatementRun(runId, access.read);
  const r = run.data;
  return (
    <FinanceShell
      tab="statements"
      crumbs={[
        { label: "Statement runs", to: "/finance/statements/runs" },
        { label: r?.code ?? "Run" },
      ]}
    >
      {!access.read ? (
        <NoAccess what="Finance" />
      ) : run.isPending ? (
        <Loading />
      ) : run.error ? (
        <ErrorNotice error={run.error} friendly={RUN_ERROR} />
      ) : r ? (
        <div className="mx-auto flex max-w-6xl flex-col gap-5">
          <header className="flex flex-wrap items-end justify-between gap-3">
            <div className="min-w-0">
              <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
                Statement run {r.code}
              </h1>
              <p className="mt-1 text-ink-subtle">
                {formatDate(r.period_from)} – {formatDate(r.as_of)} ·{" "}
                {r.branch_name ?? "All branches"}
                {r.overdue_only ? " · overdue only" : ""} · {r.sent_count} of {r.customer_count}{" "}
                sent · KES {amount(r.total)}
              </p>
            </div>
            <Link
              to="/finance/statements/runs/$runId/print"
              params={{ runId: r.id }}
              className="btn btn-outline"
            >
              <Printer aria-hidden className="size-4" /> Print all
            </Link>
          </header>
          <p className="rounded-control bg-info-50 px-4 py-3 text-sm text-ink">
            Email and WhatsApp open your own mail or WhatsApp with the statement's figures; attach
            the PDF from the statement if the customer wants it. Mark each one sent when it has
            gone.
          </p>
          <ul className="glass flex flex-col divide-y divide-line px-5" aria-label="Customers">
            {r.customers.map((c) => (
              <RunRow key={c.customer_id} run={r} row={c} manage={access.manage} />
            ))}
          </ul>
        </div>
      ) : null}
    </FinanceShell>
  );
}

function RunRow({ run, row: c, manage }: { run: StatementRun; row: RunCustomer; manage: boolean }) {
  const mark = useMarkSent(run.id);
  const [via, setVia] = useState<SentVia>("email");
  const email = runMailTo(c.email, run, c);
  const whatsApp = whatsAppTo(c.phone, runText(run, c));
  return (
    <li className="flex flex-col gap-2 py-4" aria-label={c.customer_name}>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <Link
          to="/finance/statements"
          search={{ customer: c.customer_id, from: run.period_from, to: run.as_of }}
          className="font-semibold"
        >
          {c.customer_name} · {c.customer_code}
        </Link>
        <span className="text-sm tabular-nums">
          Balance KES {amount(c.balance)} · overdue KES {amount(c.overdue)}
        </span>
      </div>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        {c.sent_at ? (
          <Pill tone="bg-success-50 text-success">Sent · {VIA_LABEL[c.sent_via ?? "other"]}</Pill>
        ) : (
          <Pill tone="bg-warning-50 text-warning">To send</Pill>
        )}
        {c.sent_at && (
          <span className="text-ink-subtle">
            {c.sent_by_name}, {formatDateTime(c.sent_at)}
          </span>
        )}
        <span className="text-ink-subtle">
          {c.contact_name ?? "No statement contact"}
          {c.phone ? ` · ${c.phone}` : ""}
          {c.email ? ` · ${c.email}` : ""}
        </span>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Link
          to="/finance/statements/$customerId/print"
          params={{ customerId: c.customer_id }}
          search={{ from: run.period_from, to: run.as_of }}
          className="btn btn-outline"
        >
          <Download aria-hidden className="size-4" /> PDF
        </Link>
        {email && (
          <a href={email} className="btn btn-outline">
            <Mail aria-hidden className="size-4" /> Email
          </a>
        )}
        {whatsApp && (
          <a href={whatsApp} target="_blank" rel="noreferrer" className="btn btn-outline">
            <MessageCircle aria-hidden className="size-4" /> WhatsApp
          </a>
        )}
        {manage && !c.sent_at && (
          <>
            <select
              aria-label={`How the statement went to ${c.customer_name}`}
              className={`${inputClass} min-h-9 w-36 py-1 text-sm`}
              value={via}
              onChange={(e) => setVia(e.target.value as SentVia)}
            >
              {(Object.keys(VIA_LABEL) as SentVia[]).map((v) => (
                <option key={v} value={v}>
                  {VIA_LABEL[v]}
                </option>
              ))}
            </select>
            <button
              type="button"
              className="btn btn-primary"
              disabled={mark.isPending}
              onClick={() => mark.mutate({ customerId: c.customer_id, via })}
            >
              {mark.isPending ? <Spinner /> : <Check aria-hidden className="size-4" />} Mark sent
            </button>
          </>
        )}
      </div>
      {mark.error && <ErrorNotice error={mark.error} friendly={RUN_ERROR} />}
    </li>
  );
}

/** Every statement in the run, one A4 page each, to print or save as one PDF. */
export function StatementRunPrintPage({ runId }: { runId: string }) {
  const access = financeAccess(useCurrentMe());
  const run = useStatementRun(runId, access.read);
  const pack = useRunStatements(runId, access.read);
  if (!access.read) return <NoAccess what="Finance" />;
  const pending = run.isPending || pack.loading;
  return (
    <main className="flex flex-col items-center gap-5 bg-surface p-6 print:bg-white print:p-0">
      <style>{"@page { size: A4; margin: 14mm; }"}</style>
      <div className="flex flex-wrap justify-center gap-2 print:hidden">
        <Link to="/finance/statements/runs/$runId" params={{ runId }} className="btn btn-outline">
          Back to the run
        </Link>
        <button
          type="button"
          className="btn btn-primary"
          disabled={pending || !!pack.error}
          onClick={() => window.print()}
        >
          Print or save as PDF
        </button>
      </div>
      {run.error && <ErrorNotice error={run.error} friendly={RUN_ERROR} />}
      {pack.error && (
        <div className="flex flex-col items-center gap-2 print:hidden">
          <ErrorNotice error={pack.error} friendly={STATEMENT_ERROR} />
          <button type="button" className="btn btn-outline" onClick={pack.retry}>
            Try again
          </button>
        </div>
      )}
      {pending && !pack.error && (
        <p className="text-muted text-sm print:hidden" role="status">
          <Spinner /> Loading statements: {pack.statements.length}
          {pack.total ? ` of ${pack.total}` : ""}
        </p>
      )}
      {pack.statements.map((s) => (
        <div key={s.customer.id} className="break-after-page">
          <StatementSheet statement={s} />
        </div>
      ))}
    </main>
  );
}
