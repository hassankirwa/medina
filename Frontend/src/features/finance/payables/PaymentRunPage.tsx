//! Finance → Payment runs → one run (designs P3, P3p; plan `finance` phase 4.4): what it pays,
//! to whom and from where; the director's decision (never the proposer's), laid out so it
//! works on a phone; marking it paid with the bank's reference per supplier (never by whoever
//! approved it); the payment entries and each supplier's remittance advice, as a PDF or a
//! printable page.

import { Link } from "@tanstack/react-router";
import { CheckCircle2, FileDown, Printer, Undo2, Wallet, XCircle } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Facts, Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { PayablesNav } from "./PayablesNav";
import { Pill } from "./Pill";
import {
  RUN_ERROR,
  RUN_STATUS_LABEL,
  RUN_STATUS_TONE,
  billCount,
  proposedBy,
  runAccess,
  runCount,
} from "./runs";
import {
  useDownloadRemittance,
  useRun,
  useStepRun,
  type PaymentRun,
  type RunStep,
  type RunSupplier,
} from "./runsApi";

export function PaymentRunPage({ runId }: { runId: string }) {
  const run = useRun(runId);
  const crumbs = [
    { label: "Payment runs", to: "/finance/payment-runs" },
    { label: run.data?.code ?? "Run" },
  ];
  return (
    <FinanceShell tab="bills" crumbs={crumbs}>
      {run.isPending ? (
        <Loading />
      ) : run.error ? (
        <ErrorNotice error={run.error} friendly={RUN_ERROR} />
      ) : (
        <RunView key={run.data.version} run={run.data} />
      )}
    </FinanceShell>
  );
}

function RunView({ run: r }: { run: PaymentRun }) {
  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5">
      <PayablesNav current="runs" />
      <header className="flex flex-wrap items-center gap-2">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Payment run {r.code}</h1>
        <Pill tone={RUN_STATUS_TONE[r.status]}>{RUN_STATUS_LABEL[r.status]}</Pill>
      </header>

      <section aria-labelledby="summary-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="summary-heading" className="sr-only">
          Summary
        </h2>
        <p className="text-3xl font-extrabold tabular-nums">KES {amount(r.total)}</p>
        <p className="mb-3 text-ink-subtle">
          {runCount(r.suppliers.length, billCount(r))} · from {r.journal_name}
        </p>
        <Facts
          rows={[
            ["Pay from", r.journal_name],
            ["Pay date", formatDate(r.pay_date)],
            ["Bills due by", formatDate(r.due_by)],
            ["Proposed by", `${r.proposed_by_name}, ${formatDateTime(r.proposed_at)}`],
            ...(r.note ? ([["Note", r.note]] as Array<[string, string]>) : []),
          ]}
        />
      </section>

      <Decision run={r} />
      <Payment run={r} />
      <Suppliers run={r} />
      <Accounting run={r} />
      <History run={r} />
    </div>
  );
}

/** One key per step, renewed once the step is answered. */
function useStep(r: PaymentRun) {
  const step = useStepRun();
  const keys = {
    approve: useIdempotencyKey(),
    reject: useIdempotencyKey(),
    cancel: useIdempotencyKey(),
    pay: useIdempotencyKey(),
  };
  const run = (
    s: RunStep,
    extra: { comment?: string; references?: Array<{ supplier_id: string; reference: string }> },
    onError?: (fields: Record<string, string>) => void,
  ) => {
    const k = keys[s];
    step.mutate(
      { id: r.id, step: s, expected_version: r.version, key: k.key(), ...extra },
      {
        onSuccess: () => k.renew(),
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) k.renew();
          if (err.code === "VALIDATION_FAILED") onError?.(fieldErrors(err.fields));
        },
      },
    );
  };
  const busy = (s: RunStep) => step.isPending && step.variables?.step === s;
  return { step, run, busy };
}

function Decision({ run: r }: { run: PaymentRun }) {
  const me = useCurrentMe();
  const access = runAccess(me);
  const { step, run, busy } = useStep(r);
  const [comment, setComment] = useState("");
  const [commentError, setCommentError] = useState<string | null>(null);
  if (!access.approve || r.status !== "awaiting_approval") return null;
  const mine = proposedBy(r, me);

  const decide = (s: "approve" | "reject") => {
    if (s === "reject" && !comment.trim()) {
      setCommentError("Say why you send it back.");
      return;
    }
    setCommentError(null);
    run(s, { comment: comment.trim() });
  };

  return (
    <section
      aria-labelledby="decision-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="decision-heading" className="text-xl font-bold">
        Decision
      </h2>
      {mine ? (
        <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          You proposed this run. Someone else with finance approval must decide it.
        </p>
      ) : (
        <Field label="Comment" hint="Required to send back." error={commentError ?? undefined}>
          {(p) => (
            <textarea
              {...p}
              maxLength={1000}
              className={`${inputClass} min-h-20 py-2`}
              value={comment}
              onChange={(e) => setComment(e.target.value)}
            />
          )}
        </Field>
      )}
      <div className="grid grid-cols-2 gap-2 sm:flex sm:flex-wrap">
        <button
          type="button"
          className="btn btn-danger-outline"
          disabled={mine || step.isPending}
          onClick={() => decide("reject")}
        >
          {busy("reject") ? (
            <Spinner className="size-5" />
          ) : (
            <Undo2 aria-hidden className="size-5" />
          )}{" "}
          Send back
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={mine || step.isPending}
          onClick={() => decide("approve")}
        >
          {busy("approve") ? (
            <Spinner className="size-5" />
          ) : (
            <CheckCircle2 aria-hidden className="size-5" />
          )}{" "}
          Approve run
        </button>
      </div>
      <ErrorNotice error={step.error} friendly={RUN_ERROR} />
    </section>
  );
}

function Payment({ run: r }: { run: PaymentRun }) {
  const me = useCurrentMe();
  const access = runAccess(me);
  const { step, run, busy } = useStep(r);
  const [refs, setRefs] = useState<Record<string, string>>({});
  const [reason, setReason] = useState("");
  const [errors, setErrors] = useState<Record<string, string>>({});
  const canPay = access.manage && r.status === "approved";
  const canCancel = access.manage && (r.status === "awaiting_approval" || r.status === "approved");
  if (!canPay && !canCancel) return null;
  const approvedIt = r.approved_by === me.user_id;

  const pay = () => {
    const references = r.suppliers
      .map((s) => ({ supplier_id: s.supplier_id, reference: (refs[s.supplier_id] ?? "").trim() }))
      .filter((x) => x.reference);
    setErrors({});
    run("pay", { references }, (fields) => {
      // The API names references by their place in the request; show them by supplier.
      const bySupplier: Record<string, string> = {};
      for (const [field, message] of Object.entries(fields)) {
        const m = /^references\[(\d+)\]/.exec(field);
        const at = m ? references[Number.parseInt(m[1]!, 10)] : undefined;
        bySupplier[at?.supplier_id ?? field] = message;
      }
      setErrors(bySupplier);
    });
  };
  const cancel = () => {
    if (!reason.trim()) {
      setErrors({ reason: "Say why you cancel it." });
      return;
    }
    setErrors({});
    run("cancel", { comment: reason.trim() });
  };

  return (
    <section
      aria-labelledby="payment-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="payment-heading" className="text-xl font-bold">
        {canPay ? "Mark paid" : "Waiting for approval"}
      </h2>
      {canPay ? (
        approvedIt ? (
          <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
            You approved this run. Someone else in finance marks it paid.
          </p>
        ) : (
          <>
            <p className="text-sm text-ink-subtle">
              Pay each supplier from {r.journal_name}, then type the bank&apos;s or M-Pesa&apos;s
              reference. Marking the run paid posts one payment per supplier and matches it to the
              bills.
            </p>
            <div className="grid gap-3 sm:grid-cols-2">
              {r.suppliers.map((s) => (
                <Field
                  key={s.supplier_id}
                  label={`Reference, ${s.supplier_name}`}
                  hint={`KES ${amount(s.amount)} · optional`}
                  error={errors[s.supplier_id]}
                >
                  {(p) => (
                    <input
                      {...p}
                      maxLength={100}
                      className={inputClass}
                      value={refs[s.supplier_id] ?? ""}
                      onChange={(e) => setRefs({ ...refs, [s.supplier_id]: e.target.value })}
                    />
                  )}
                </Field>
              ))}
            </div>
          </>
        )
      ) : (
        <p className="text-sm text-ink-subtle">
          The director approves the run; then it is paid and marked paid here.
        </p>
      )}
      {canCancel && (
        <Field label="Reason to cancel" hint="Required to cancel." error={errors.reason}>
          {(p) => (
            <input
              {...p}
              maxLength={500}
              className={inputClass}
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
          )}
        </Field>
      )}
      <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
        {canPay && !approvedIt && (
          <button type="button" className="btn btn-primary" disabled={step.isPending} onClick={pay}>
            {busy("pay") ? (
              <Spinner className="size-5" />
            ) : (
              <Wallet aria-hidden className="size-5" />
            )}{" "}
            Mark paid
          </button>
        )}
        {canCancel && (
          <button
            type="button"
            className="btn btn-danger-outline"
            disabled={step.isPending}
            onClick={cancel}
          >
            {busy("cancel") ? (
              <Spinner className="size-5" />
            ) : (
              <XCircle aria-hidden className="size-5" />
            )}{" "}
            Cancel run
          </button>
        )}
      </div>
      <ErrorNotice
        error={step.error?.code === "VALIDATION_FAILED" ? null : step.error}
        friendly={RUN_ERROR}
      />
    </section>
  );
}

function Suppliers({ run: r }: { run: PaymentRun }) {
  const paid = r.status === "paid";
  return (
    <section
      aria-labelledby="suppliers-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="suppliers-heading" className="text-xl font-bold">
        Suppliers and bills
      </h2>
      <ul className="flex flex-col gap-3">
        {r.suppliers.map((s) => (
          <SupplierCard key={s.supplier_id} run={r} supplier={s} paid={paid} />
        ))}
      </ul>
      <p className="flex flex-wrap justify-between gap-2 border-t border-line pt-3 text-lg">
        <span>{runCount(r.suppliers.length, billCount(r))}</span>
        <b className="tabular-nums">Total KES {amount(r.total)}</b>
      </p>
    </section>
  );
}

function SupplierCard({
  run: r,
  supplier: s,
  paid,
}: {
  run: PaymentRun;
  supplier: RunSupplier;
  paid: boolean;
}) {
  const download = useDownloadRemittance();
  return (
    <li className="rounded-control border border-line p-3">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <b>{s.supplier_name}</b>
        <b className="tabular-nums">KES {amount(s.amount)}</b>
      </div>
      <ul className="mt-1 text-sm">
        {s.bills.map((b) => (
          <li key={b.bill_id} className="flex flex-wrap justify-between gap-x-4">
            <span>
              <Link to="/finance/bills/$billId" params={{ billId: b.bill_id }}>
                {b.bill_code}
              </Link>{" "}
              · invoice {b.supplier_invoice} · due {formatDate(b.due_date)}
            </span>
            <span className="tabular-nums">{amount(b.amount)}</span>
          </li>
        ))}
      </ul>
      {paid && (
        <div className="mt-2 flex flex-col gap-2 border-t border-line pt-2 text-sm">
          <p>
            Paid as{" "}
            {s.entry_id ? (
              <Link
                to="/finance/journals/$entryId"
                params={{ entryId: s.entry_id }}
                className="font-semibold"
              >
                {s.entry_code}
              </Link>
            ) : (
              "—"
            )}
            {s.reference ? ` · reference ${s.reference}` : ""}
          </p>
          <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
            <button
              type="button"
              className="btn btn-outline"
              disabled={download.isPending}
              onClick={() =>
                download.mutate({
                  runId: r.id,
                  supplierId: s.supplier_id,
                  fallback: `remittance-${r.code}-${s.supplier_code}.pdf`,
                })
              }
            >
              {download.isPending ? (
                <Spinner className="size-5" />
              ) : (
                <FileDown aria-hidden className="size-5" />
              )}{" "}
              Remittance PDF, {s.supplier_name}
            </button>
            <Link
              to="/finance/payment-runs/$runId/remittance/$supplierId"
              params={{ runId: r.id, supplierId: s.supplier_id }}
              className="btn btn-outline"
            >
              <Printer aria-hidden className="size-5" /> Printable remittance, {s.supplier_name}
            </Link>
          </div>
          <ErrorNotice error={download.error} friendly={RUN_ERROR} />
        </div>
      )}
    </li>
  );
}

function Accounting({ run: r }: { run: PaymentRun }) {
  return (
    <section
      aria-labelledby="accounting-heading"
      className="glass flex flex-col gap-2 px-5 py-5 sm:px-7"
    >
      <h2 id="accounting-heading" className="text-xl font-bold">
        Accounting
      </h2>
      {r.status === "paid" ? (
        <p>
          One payment entry per supplier in the {r.journal_name} journal, each matched to its bills:{" "}
          {r.suppliers
            .map((s) => s.entry_code)
            .filter(Boolean)
            .join(", ")}
          .
        </p>
      ) : r.status === "cancelled" || r.status === "rejected" ? (
        <p>Nothing was posted. The bills can go on another run.</p>
      ) : (
        <p>
          Marking the run paid posts one entry per supplier in the {r.journal_name} journal:
          Payables control debited for the supplier, the {r.journal_name} account credited, dated{" "}
          {formatDate(r.pay_date)}, and matches it to each bill.
        </p>
      )}
    </section>
  );
}

function History({ run: r }: { run: PaymentRun }) {
  const rows: Array<[string, string]> = [
    ["Proposed", `${r.proposed_by_name}, ${formatDateTime(r.proposed_at)}`],
  ];
  if (r.approved_by_name && r.approved_at)
    rows.push(["Approved", `${r.approved_by_name}, ${formatDateTime(r.approved_at)}`]);
  if (r.decision_comment)
    rows.push([
      r.status === "rejected" ? "Sent back" : "Approver's comment",
      `“${r.decision_comment}”`,
    ]);
  if (r.paid_by_name && r.paid_at)
    rows.push(["Marked paid", `${r.paid_by_name}, ${formatDateTime(r.paid_at)}`]);
  if (r.cancelled_by_name && r.cancelled_at)
    rows.push([
      "Cancelled",
      `${r.cancelled_by_name}, ${formatDateTime(r.cancelled_at)}: “${r.cancel_reason ?? ""}”`,
    ]);
  return (
    <section aria-labelledby="history-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="history-heading" className="mb-3 text-xl font-bold">
        History
      </h2>
      <Facts rows={rows} />
    </section>
  );
}
