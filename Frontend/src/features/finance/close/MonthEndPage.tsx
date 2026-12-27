//! Finance → Month end → Close (plan `finance` phase 9; design A1): the months with their
//! status, and the chosen month's checklist, figures, steps and history. Finance asks the
//! director to close when every blocking check passes; the director closes (never the one who
//! asked), sends back with a comment, or re-opens a closed month with a reason. Months close in
//! order; a closed month takes no posting until re-opened.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, CircleAlert, Info, Lock, LockOpen, Undo2 } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../../../api/client";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { amount, monthLabel } from "../finance";
import { StatementBalances } from "../dailyClose/StatementBalances";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import {
  CLOSE_ERROR,
  EVENT_LABEL,
  PERIOD_STATUS_LABEL,
  PERIOD_STATUS_TONE,
  STEP_LABEL,
  blockers,
  closeAccess,
  periodSteps,
  stepNeedsComment,
  type CheckItem,
  type PeriodStep,
  type PeriodView,
} from "./close";
import { usePeriod, usePeriodStep, usePeriods } from "./closeApi";
import { CloseNav } from "./CloseNav";

export interface CloseSearch {
  /** `YYYY-MM`. */
  month?: string;
}

export function MonthEndPage({ month }: CloseSearch) {
  const navigate = useNavigate();
  const periods = usePeriods();
  // The oldest month not closed is the one to work on.
  const chosen =
    month ??
    periods.data?.findLast((p) => p.status !== "closed")?.month ??
    periods.data?.[0]?.month;
  const view = usePeriod(chosen);
  return (
    <FinanceShell tab="close" crumbs={[{ label: "Month end" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <CloseNav current="close" />
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Month-end close</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            Finance asks to close a month once its checks pass; the director closes it. Nothing
            posts into a closed month until the director re-opens it with a reason.
          </p>
        </header>
        {periods.isPending ? (
          <Loading />
        ) : periods.error ? (
          <ErrorNotice error={periods.error} friendly={CLOSE_ERROR} />
        ) : (
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-[16rem_minmax(0,1fr)]">
            <nav aria-label="Months" className="glass min-w-0 self-start px-3 py-3">
              <ul className="flex gap-1 overflow-x-auto lg:flex-col">
                {periods.data.map((p) => (
                  <li key={p.month} className="shrink-0">
                    <button
                      type="button"
                      aria-current={p.month === chosen ? "true" : undefined}
                      onClick={() =>
                        void navigate({ to: "/finance/close", search: { month: p.month } })
                      }
                      className={clsx(
                        "flex min-h-11 w-full items-center justify-between gap-3 rounded-control px-3 text-left text-sm",
                        p.month === chosen
                          ? "bg-brand-50 font-bold text-brand-700"
                          : "hover:bg-brand-50/50",
                      )}
                    >
                      {monthLabel(p.month)}
                      <Pill tone={PERIOD_STATUS_TONE[p.status]}>
                        {PERIOD_STATUS_LABEL[p.status]}
                      </Pill>
                    </button>
                  </li>
                ))}
              </ul>
            </nav>
            {view.isPending ? (
              <Loading />
            ) : view.error ? (
              <ErrorNotice error={view.error} friendly={CLOSE_ERROR} />
            ) : (
              <MonthPanel view={view.data} />
            )}
          </div>
        )}
      </div>
    </FinanceShell>
  );
}

function MonthPanel({ view }: { view: PeriodView }) {
  const me = useCurrentMe();
  const access = closeAccess(me);
  const p = view.period;
  const steps = periodSteps(view, access, me);
  const failing = blockers(view.checks);
  const [step, setStep] = useState<PeriodStep | null>(null);
  const f = view.figures;
  return (
    <section
      aria-labelledby="month-heading"
      className="glass flex min-w-0 flex-col gap-5 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 id="month-heading" className="flex items-center gap-3 text-xl font-bold">
          {monthLabel(p.month)}
          <Pill tone={PERIOD_STATUS_TONE[p.status]}>{PERIOD_STATUS_LABEL[p.status]}</Pill>
        </h2>
        <Link to="/finance/export" search={{ month: p.month }} className="text-sm font-semibold">
          Summary journals
        </Link>
      </div>
      {p.status === "closing" && p.requested_by_name && (
        <p className="text-sm">
          {p.requested_by_name} asked to close
          {p.requested_at ? ` on ${formatDateTime(p.requested_at)}` : ""}.
          {p.requested_by === me.user_id && access.approve
            ? " You asked, so another director closes it."
            : ""}
        </p>
      )}
      <dl className="grid grid-cols-2 gap-3 text-sm sm:grid-cols-3">
        <Figure label="Entries" value={String(f.entries)} />
        <Figure label="Debits" value={`KES ${amount(f.debits)}`} />
        <Figure label="Credits" value={`KES ${amount(f.credits)}`} />
      </dl>
      <div>
        <h3 className="text-lg font-bold">Checklist</h3>
        <ul className="mt-2 divide-y divide-line rounded-card border border-line bg-white">
          {view.checks.map((c) => (
            <CheckRow key={c.key} check={c} />
          ))}
        </ul>
      </div>
      <StatementBalances month={p.month} manage={access.manage} />
      {steps.length > 0 && (
        <div className="flex flex-col gap-2">
          {steps.includes("request-close") && failing.length > 0 && (
            <p className="text-sm text-danger">
              Fix {failing.length === 1 ? "the check" : `the ${failing.length} checks`} in red
              before asking to close.
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            {steps.map((s) => (
              <button
                key={s}
                type="button"
                className={clsx("btn", s === "send-back" ? "btn-outline" : "btn-primary")}
                disabled={(s === "request-close" || s === "close") && failing.length > 0}
                onClick={() => setStep(s)}
              >
                {s === "close" ? (
                  <Lock aria-hidden className="size-4" />
                ) : s === "reopen" ? (
                  <LockOpen aria-hidden className="size-4" />
                ) : s === "send-back" ? (
                  <Undo2 aria-hidden className="size-4" />
                ) : (
                  <Check aria-hidden className="size-4" />
                )}{" "}
                {STEP_LABEL[s]}
              </button>
            ))}
          </div>
        </div>
      )}
      <div>
        <h3 className="text-lg font-bold">History</h3>
        {p.events.length === 0 ? (
          <p className="mt-1 text-sm text-ink-subtle">Nothing yet: the month has stayed open.</p>
        ) : (
          <ol className="mt-2 flex flex-col gap-2 text-sm">
            {p.events
              .slice()
              .reverse()
              .map((e, i) => (
                <li key={i} className="rounded-control border border-line bg-white px-3 py-2">
                  <span className="font-semibold">{EVENT_LABEL[e.action] ?? e.action}</span> by{" "}
                  {e.by_name} · {formatDateTime(e.at)}
                  {e.comment && <span className="block text-ink-subtle">“{e.comment}”</span>}
                </li>
              ))}
          </ol>
        )}
      </div>
      {step && <StepDialog view={view} step={step} onClose={() => setStep(null)} />}
    </section>
  );
}

function Figure({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-control border border-line bg-white px-3 py-2">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className="font-semibold tabular-nums">{value}</dd>
    </div>
  );
}

function CheckRow({ check: c }: { check: CheckItem }) {
  const Icon = c.ok ? Check : c.blocking ? CircleAlert : Info;
  return (
    <li
      className="flex items-start gap-3 px-4 py-3"
      aria-label={`${c.label}: ${!c.blocking ? "for information" : c.ok ? "done" : "blocks the close"}`}
    >
      <Icon
        aria-hidden
        className={clsx(
          "mt-0.5 size-5 shrink-0",
          c.ok ? "text-success" : c.blocking ? "text-danger" : "text-ink-subtle",
        )}
      />
      <div className="min-w-0">
        <p className={clsx("font-semibold", !c.ok && c.blocking && "text-danger")}>{c.label}</p>
        {c.detail && <p className="text-sm text-ink-subtle">{c.detail}</p>}
      </div>
      {!c.blocking && (
        <span className="ml-auto shrink-0 text-xs text-ink-subtle">For information</span>
      )}
    </li>
  );
}

function StepDialog({
  view,
  step,
  onClose,
}: {
  view: PeriodView;
  step: PeriodStep;
  onClose: () => void;
}) {
  const move = usePeriodStep();
  const idem = useIdempotencyKey();
  const [comment, setComment] = useState("");
  const needs = stepNeedsComment(step);
  const errors =
    move.error instanceof ApiError && move.error.code === "VALIDATION_FAILED"
      ? fieldErrors(move.error.fields)
      : {};
  const label = monthLabel(view.period.month);
  const description: Record<PeriodStep, string> = {
    "request-close": `The director closes ${label} once they have checked it.`,
    close: `Nothing will post into ${label} until a director re-opens it.`,
    "send-back": `${label} goes back to open. Say what finance should fix.`,
    reopen: `Postings into ${label} are accepted again until it closes once more.`,
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`${STEP_LABEL[step]}: ${label}`}
      description={description[step]}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          move.mutate(
            {
              month: view.period.month,
              step,
              expected_version: view.period.version,
              comment: needs ? comment : null,
              key: idem.key(),
            },
            {
              onSuccess: () => {
                idem.renew();
                onClose();
              },
            },
          );
        }}
      >
        {needs && (
          <Field
            label={step === "reopen" ? "Reason" : "Comment for finance"}
            hint="Up to 500 characters"
            error={errors.comment}
          >
            {(f) => (
              <textarea
                {...f}
                rows={3}
                maxLength={500}
                className={inputClass}
                value={comment}
                onChange={(e) => setComment(e.target.value)}
              />
            )}
          </Field>
        )}
        {move.error &&
          !(move.error instanceof ApiError && move.error.code === "VALIDATION_FAILED") && (
            <ErrorNotice error={move.error} friendly={CLOSE_ERROR} />
          )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={move.isPending || (needs && comment.trim() === "")}
          >
            {move.isPending ? <Spinner /> : <Check aria-hidden className="size-4" />}{" "}
            {STEP_LABEL[step]}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
