//! Finance → Month end → One manual adjustment (plan `finance` phase 9; designs J3, X1f): its
//! lines and who made, decided and posted it. The director approves or sends it back with a
//! comment (never its maker); finance posts it (never the approver) or cancels it until posted.
//! Once posted it is a ledger entry: it never changes, a reversal undoes it.

import { Link } from "@tanstack/react-router";
import { Check, Send, Undo2, X } from "lucide-react";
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
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import {
  ADJUSTMENT_STATUS_LABEL,
  ADJUSTMENT_STATUS_TONE,
  ADJUSTMENT_STEP_LABEL,
  CLOSE_ERROR,
  POSTED_IS_FINAL,
  adjustmentSteps,
  closeAccess,
  type Adjustment,
  type AdjustmentStep,
} from "./close";
import { useAdjustment, useAdjustmentStep } from "./closeApi";
import { CloseNav } from "./CloseNav";

export function AdjustmentPage({ adjustmentId }: { adjustmentId: string }) {
  const adjustment = useAdjustment(adjustmentId);
  return (
    <FinanceShell
      tab="close"
      crumbs={[
        { label: "Month end", to: "/finance/close" },
        { label: "Adjustments", to: "/finance/adjustments" },
        { label: adjustment.data?.code ?? "Adjustment" },
      ]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <CloseNav current="adjustments" />
        {adjustment.isPending ? (
          <Loading />
        ) : adjustment.error ? (
          <ErrorNotice error={adjustment.error} friendly={CLOSE_ERROR} />
        ) : (
          <Detail a={adjustment.data} />
        )}
      </div>
    </FinanceShell>
  );
}

const ICON: Record<AdjustmentStep, typeof Check> = {
  approve: Check,
  reject: Undo2,
  post: Send,
  cancel: X,
};

function Detail({ a }: { a: Adjustment }) {
  const me = useCurrentMe();
  const steps = adjustmentSteps(a, closeAccess(me), me);
  const [step, setStep] = useState<AdjustmentStep | null>(null);
  const mine = a.created_by === me.user_id;
  return (
    <>
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h1 className="flex flex-wrap items-center gap-3 text-2xl font-extrabold tracking-tight sm:text-3xl">
            <span className="font-mono">{a.code}</span>
            <Pill tone={ADJUSTMENT_STATUS_TONE[a.status]}>{ADJUSTMENT_STATUS_LABEL[a.status]}</Pill>
          </h1>
          <p className="mt-1 max-w-3xl">{a.description}</p>
        </div>
        <span className="text-xl font-bold tabular-nums">KES {amount(a.total)}</span>
      </header>

      <section className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
        <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-2">
          <Fact label="Date" value={formatDate(a.date)} />
          <Fact label="Branch" value={a.branch_name} />
          <Fact label="Made by" value={`${a.created_by_name} · ${formatDateTime(a.created_at)}`} />
          {a.decided_by_name && a.decided_at && (
            <Fact
              label={a.status === "rejected" ? "Sent back by" : "Approved by"}
              value={`${a.decided_by_name} · ${formatDateTime(a.decided_at)}`}
            />
          )}
          {a.decision_comment && <Fact label="Comment" value={`“${a.decision_comment}”`} />}
          {a.posted_by_name && a.posted_at && (
            <Fact
              label="Posted by"
              value={`${a.posted_by_name} · ${formatDateTime(a.posted_at)}`}
            />
          )}
          {a.statement_reference && <Fact label="Statement line" value={a.statement_reference} />}
        </dl>
        {a.entry_id && a.entry_code && (
          <p className="text-sm">
            Ledger entry{" "}
            <Link
              to="/finance/journals/$entryId"
              params={{ entryId: a.entry_id }}
              className="font-mono"
            >
              {a.entry_code}
            </Link>
            . {POSTED_IS_FINAL}
          </p>
        )}
        <div className="overflow-x-auto rounded-card border border-line bg-white">
          <table className="w-full min-w-[36rem] border-collapse text-sm">
            <caption className="sr-only">Lines</caption>
            <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
              <tr className="text-left">
                <th scope="col" className="px-3 py-2">
                  Account
                </th>
                <th scope="col" className="px-3 py-2">
                  Customer / supplier
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Debit
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Credit
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {a.lines.map((l, i) => (
                <tr key={i} className="align-top">
                  <td className="px-3 py-2">
                    {l.account_code} {l.account_name}
                    {l.description && (
                      <span className="block text-xs text-ink-subtle">{l.description}</span>
                    )}
                  </td>
                  <td className="px-3 py-2">{l.customer_name ?? l.supplier_name ?? "—"}</td>
                  <td className="px-3 py-2 text-right tabular-nums">
                    {l.debit ? amount(l.debit) : ""}
                  </td>
                  <td className="px-3 py-2 text-right tabular-nums">
                    {l.credit ? amount(l.credit) : ""}
                  </td>
                </tr>
              ))}
            </tbody>
            <tfoot>
              <tr className="border-t border-line font-semibold">
                <th scope="row" colSpan={2} className="px-3 py-2 text-left">
                  Totals <span className="text-success">Balanced ✓</span>
                </th>
                <td className="px-3 py-2 text-right tabular-nums">KES {amount(a.total)}</td>
                <td className="px-3 py-2 text-right tabular-nums">KES {amount(a.total)}</td>
              </tr>
            </tfoot>
          </table>
        </div>
        {a.status === "awaiting_approval" && mine && (
          <p className="text-sm text-ink-subtle">You made this: another director approves it.</p>
        )}
        {steps.length > 0 && (
          <div className="flex flex-wrap gap-2">
            {steps.map((s) => {
              const Icon = ICON[s];
              return (
                <button
                  key={s}
                  type="button"
                  className={
                    s === "approve" || s === "post" ? "btn btn-primary" : "btn btn-outline"
                  }
                  onClick={() => setStep(s)}
                >
                  <Icon aria-hidden className="size-4" /> {ADJUSTMENT_STEP_LABEL[s]}
                </button>
              );
            })}
          </div>
        )}
      </section>
      {step && <StepDialog a={a} step={step} onClose={() => setStep(null)} />}
    </>
  );
}

function Fact({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex gap-2">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className="font-semibold">{value}</dd>
    </div>
  );
}

const SAYS: Record<AdjustmentStep, string> = {
  approve: "Finance then posts it to the Adjustments journal.",
  reject: "It goes back to finance with your comment. They make a new one if needed.",
  post: "It becomes a ledger entry in the Adjustments journal and never changes after.",
  cancel: "It is withdrawn and never posts.",
};

function StepDialog({
  a,
  step,
  onClose,
}: {
  a: Adjustment;
  step: AdjustmentStep;
  onClose: () => void;
}) {
  const move = useAdjustmentStep();
  const idem = useIdempotencyKey();
  const [comment, setComment] = useState("");
  const asks = step === "approve" || step === "reject";
  const errors =
    move.error instanceof ApiError && move.error.code === "VALIDATION_FAILED"
      ? fieldErrors(move.error.fields)
      : {};
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`${ADJUSTMENT_STEP_LABEL[step]}: ${a.code}`}
      description={SAYS[step]}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          move.mutate(
            {
              id: a.id,
              step,
              expected_version: a.version,
              comment: asks ? comment : null,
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
        {asks && (
          <Field
            label={step === "reject" ? "Comment for finance" : "Comment (optional)"}
            hint="Up to 1000 characters"
            error={errors.comment}
          >
            {(f) => (
              <textarea
                {...f}
                rows={3}
                maxLength={1000}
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
            Back
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={move.isPending || (step === "reject" && comment.trim() === "")}
          >
            {move.isPending && <Spinner />} {ADJUSTMENT_STEP_LABEL[step]}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
