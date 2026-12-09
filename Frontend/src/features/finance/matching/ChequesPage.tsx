//! Finance → Payments → Cheques (plan `finance` phase 6; design F8): every cheque a customer
//! paid with, received → banked → cleared, or bounced when the bank statement returns it (the
//! bounce is confirmed on Bank matching and reverses the payment). Finance records the banked
//! and cleared dates; the director and the auditor read.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Check } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../../../api/client";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { ReceiptsNav } from "../receipts/parts";
import { paymentAccess } from "../receipts/payments";
import { MATCHING_ERROR, STAGE_LABEL, STAGE_TONE, chequeStage, nextChequeStep } from "./matching";
import { useChequeStep, useCheques, type Cheque, type ChequeStep } from "./matchingApi";

export function ChequesPage() {
  const access = paymentAccess(useCurrentMe());
  const [open, setOpen] = useState(true);
  const cheques = useCheques(open);
  const [step, setStep] = useState<{ cheque: Cheque; step: ChequeStep } | null>(null);
  return (
    <FinanceShell
      tab="payments"
      crumbs={[{ label: "Payments", to: "/finance/payments" }, { label: "Cheques" }]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <ReceiptsNav current="cheques" />
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Cheques</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            Cheques customers paid with: received, banked, then cleared. A cheque the bank returns
            is confirmed as bounced on Bank matching, which reverses its payment.
          </p>
        </header>
        <section
          aria-labelledby="cheques-heading"
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
        >
          <div className="flex flex-wrap items-center justify-between gap-3">
            <h2 id="cheques-heading" className="text-xl font-bold">
              Register
            </h2>
            <div role="group" aria-label="Show cheques" className="flex flex-wrap gap-2">
              {[
                { value: true, label: "Not cleared yet" },
                { value: false, label: "All cheques" },
              ].map((x) => (
                <button
                  key={x.label}
                  type="button"
                  aria-pressed={open === x.value}
                  onClick={() => setOpen(x.value)}
                  className={clsx(
                    "chip border px-2.5 py-1",
                    open === x.value
                      ? "border-brand-600 bg-brand-50 text-brand-700"
                      : "border-line bg-white text-ink",
                  )}
                >
                  {x.label}
                </button>
              ))}
            </div>
          </div>
          {cheques.isPending ? (
            <Loading />
          ) : cheques.error ? (
            <ErrorNotice error={cheques.error} friendly={MATCHING_ERROR} />
          ) : cheques.data.items.length === 0 ? (
            <p className="text-sm text-ink-subtle">
              {open ? "Every cheque has cleared or bounced." : "No cheques recorded yet."}
            </p>
          ) : (
            <ul className="divide-y divide-line rounded-card border border-line bg-white">
              {cheques.data.items.map((c) => (
                <ChequeItem
                  key={c.payment_id}
                  cheque={c}
                  manage={access.manage}
                  onStep={(s) => setStep({ cheque: c, step: s })}
                />
              ))}
            </ul>
          )}
        </section>
        {step && <StepDialog {...step} onClose={() => setStep(null)} />}
      </div>
    </FinanceShell>
  );
}

function ChequeItem({
  cheque: c,
  manage,
  onStep,
}: {
  cheque: Cheque;
  manage: boolean;
  onStep: (s: ChequeStep) => void;
}) {
  const stage = chequeStage(c);
  const next = nextChequeStep(c);
  return (
    <li
      className="flex flex-col gap-2 px-4 py-3"
      aria-label={`Cheque ${c.number}, KES ${amount(c.amount)}`}
    >
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1">
          <span className="font-mono text-sm font-semibold">Cheque {c.number}</span>
          {c.bank && <span className="text-sm text-ink-subtle">{c.bank}</span>}
          <Link
            to="/customers/$customerId"
            params={{ customerId: c.customer_id }}
            className="text-sm font-semibold"
          >
            {c.customer_name}
          </Link>
        </div>
        <span className="font-semibold tabular-nums">KES {amount(c.amount)}</span>
      </div>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <Pill tone={STAGE_TONE[stage]}>{STAGE_LABEL[stage]}</Pill>
        <span className="text-ink-subtle">
          {[
            `Received ${formatDate(c.received_on)}`,
            c.banked_on && `banked ${formatDate(c.banked_on)}`,
            c.cleared_on && `cleared ${formatDate(c.cleared_on)}`,
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
        <Link to="/finance/payments" search={{ payment: c.payment_id }}>
          {c.payment_code}
        </Link>
      </div>
      {manage && next && (
        <div>
          <button type="button" className="btn btn-outline" onClick={() => onStep(next)}>
            <Check aria-hidden className="size-4" />{" "}
            {next === "banked" ? "Mark banked" : "Mark cleared"}
          </button>
        </div>
      )}
    </li>
  );
}

function StepDialog({
  cheque: c,
  step,
  onClose,
}: {
  cheque: Cheque;
  step: ChequeStep;
  onClose: () => void;
}) {
  const move = useChequeStep();
  const [date, setDate] = useState(localToday());
  const errors =
    move.error instanceof ApiError && move.error.code === "VALIDATION_FAILED"
      ? fieldErrors(move.error.fields)
      : {};
  const earliest = step === "cleared" ? (c.banked_on ?? c.received_on) : c.received_on;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={step === "banked" ? `Cheque ${c.number} banked` : `Cheque ${c.number} cleared`}
      description={`KES ${amount(c.amount)} from ${c.customer_name}`}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          move.mutate(
            { id: c.payment_id, step, expected_version: c.version, date },
            { onSuccess: onClose },
          );
        }}
      >
        <Field
          label={step === "banked" ? "Date banked" : "Date cleared"}
          hint={`Not before ${formatDate(earliest)}, not after today`}
          error={errors.date}
        >
          {(f) => (
            <input
              {...f}
              type="date"
              min={earliest}
              max={localToday()}
              className={inputClass}
              value={date}
              onChange={(e) => setDate(e.target.value)}
            />
          )}
        </Field>
        {move.error &&
          !(move.error instanceof ApiError && move.error.code === "VALIDATION_FAILED") && (
            <ErrorNotice error={move.error} friendly={MATCHING_ERROR} />
          )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={move.isPending}>
            {move.isPending ? <Spinner /> : <Check aria-hidden className="size-4" />} Save
          </button>
        </div>
      </form>
    </Dialog>
  );
}
