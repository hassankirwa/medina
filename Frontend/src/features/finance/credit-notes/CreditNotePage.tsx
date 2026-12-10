//! Finance → Credit notes → One credit note (design F4 detail; plan `finance` phase 7.8): its
//! lines and VAT, who raised and decided it. The maker (or finance) edits a draft or one sent
//! back and submits it; the director approves it (posting it) or sends it back with a comment,
//! never their own. Once posted it shows what settled the invoice and what stays on account.

import { Link } from "@tanstack/react-router";
import { Check, Pencil, Send, Undo2, X } from "lucide-react";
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
import { InvoicesNav } from "../invoices/InvoicesNav";
import {
  CREDIT_STATUS_LABEL,
  CREDIT_STATUS_TONE,
  CREDIT_STEP_LABEL,
  INVOICE_ERROR,
  REASON_LABEL,
  cents,
  creditAccess,
  creditSteps,
  reasonsFor,
  vatByCode,
  type CreditNote,
  type CreditNoteStep,
} from "../invoices/invoices";
import {
  useCreditNote,
  useCreditNoteStep,
  useInvoice,
  useUpdateCreditNote,
} from "../invoices/invoicesApi";
import { CreditForm } from "./CreditForm";

export function CreditNotePage({ creditNoteId }: { creditNoteId: string }) {
  const note = useCreditNote(creditNoteId);
  return (
    <FinanceShell
      tab="invoices"
      credit
      crumbs={[
        { label: "Credit notes", to: "/finance/credit-notes" },
        { label: note.data?.code ?? "Credit note" },
      ]}
    >
      <div className="mx-auto flex max-w-5xl flex-col gap-5">
        <InvoicesNav current="credit" />
        {note.isPending ? (
          <Loading />
        ) : note.error ? (
          <ErrorNotice error={note.error} friendly={INVOICE_ERROR} />
        ) : (
          <Detail n={note.data} />
        )}
      </div>
    </FinanceShell>
  );
}

const ICON: Record<CreditNoteStep, typeof Check> = {
  submit: Send,
  approve: Check,
  send_back: Undo2,
  cancel: X,
};

function Detail({ n }: { n: CreditNote }) {
  const me = useCurrentMe();
  const access = creditAccess(me);
  const steps = creditSteps(n, access, me);
  const [step, setStep] = useState<CreditNoteStep | null>(null);
  const [editing, setEditing] = useState(false);
  const mine = n.created_by === me.user_id;
  // Only the maker changes or submits it; finance may cancel it.
  const editable = (n.status === "draft" || n.status === "sent_back") && mine;
  return (
    <>
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h1 className="flex flex-wrap items-center gap-3 text-2xl font-extrabold tracking-tight sm:text-3xl">
            <span className="font-mono">{n.code ?? "Draft credit note"}</span>
            <Pill tone={CREDIT_STATUS_TONE[n.status]}>{CREDIT_STATUS_LABEL[n.status]}</Pill>
          </h1>
          <p className="mt-1">
            {REASON_LABEL[n.reason]} · {n.customer_name} · {n.site_name}
          </p>
        </div>
        <span className="text-xl font-bold tabular-nums">KES {amount(n.gross)}</span>
      </header>

      {n.status === "sent_back" && n.decision_comment && (
        <p role="note" className="rounded-control bg-danger-50 px-4 py-3 text-sm text-danger">
          Sent back by {n.decided_by_name}: “{n.decision_comment}”. Change it and submit again, or
          cancel it.
        </p>
      )}

      <section className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
        <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-2">
          <Fact
            label="Invoice"
            value={
              <Link
                to="/finance/invoices/$invoiceId"
                params={{ invoiceId: n.invoice_id }}
                className="font-mono"
              >
                {n.invoice_code ?? "Invoice"}
              </Link>
            }
          />
          <Fact
            label="Raised by"
            value={`${n.created_by_name} · ${formatDateTime(n.created_at)}`}
          />
          {n.submitted_at && <Fact label="Submitted" value={formatDateTime(n.submitted_at)} />}
          {n.status === "posted" && n.decided_by_name && n.decided_at && (
            <Fact
              label="Approved by"
              value={`${n.decided_by_name} · ${formatDateTime(n.decided_at)}`}
            />
          )}
          {n.status === "posted" && n.decision_comment && (
            <Fact label="Comment" value={`“${n.decision_comment}”`} />
          )}
          {n.cancel_reason && <Fact label="Cancelled because" value={`“${n.cancel_reason}”`} />}
          {n.credit_date && <Fact label="Credit date" value={formatDate(n.credit_date)} />}
        </dl>
        <p className="text-sm">
          <span className="text-ink-subtle">What happened:</span> {n.note}
        </p>
        {editing ? <Edit n={n} onDone={() => setEditing(false)} /> : <Lines n={n} />}
        {n.status === "posted" && <Settlement n={n} />}
        {n.status === "awaiting_approval" && mine && (
          <p className="text-sm text-ink-subtle">You raised this: a director approves it.</p>
        )}
        {!editing && (steps.length > 0 || editable) && (
          <div className="flex flex-wrap gap-2">
            {editable && (
              <button type="button" className="btn btn-outline" onClick={() => setEditing(true)}>
                <Pencil aria-hidden className="size-4" /> Edit
              </button>
            )}
            {steps.map((s) => {
              const Icon = ICON[s];
              return (
                <button
                  key={s}
                  type="button"
                  className={
                    s === "approve" || s === "submit" ? "btn btn-primary" : "btn btn-outline"
                  }
                  onClick={() => setStep(s)}
                >
                  <Icon aria-hidden className="size-4" /> {CREDIT_STEP_LABEL[s]}
                </button>
              );
            })}
          </div>
        )}
      </section>
      {step && <StepDialog n={n} step={step} onClose={() => setStep(null)} />}
    </>
  );
}

function Fact({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="flex gap-2">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className="font-semibold">{value}</dd>
    </div>
  );
}

function Lines({ n }: { n: CreditNote }) {
  const r = "px-3 py-2 text-right tabular-nums";
  return (
    <div className="flex flex-col gap-3">
      <div className="overflow-x-auto rounded-card border border-line bg-white">
        <table className="w-full min-w-[36rem] border-collapse text-sm">
          <caption className="sr-only">Credited lines</caption>
          <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
            <tr className="text-left">
              <th scope="col" className="px-3 py-2">
                Item
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Units
              </th>
              <th scope="col" className="px-3 py-2">
                Tax
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Net
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                VAT
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Gross
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {n.lines.map((l) => (
              <tr key={l.line_no} data-testid="credit-line">
                <td className="px-3 py-2">
                  {l.product_name}
                  <span className="block text-xs text-ink-subtle">
                    Invoice line {l.invoice_line_no}
                  </span>
                </td>
                <td className={r}>{l.quantity ? `${l.quantity} ${l.unit_code}` : "—"}</td>
                <td className="px-3 py-2 font-mono">{l.tax_code}</td>
                <td className={r}>{amount(l.net)}</td>
                <td className={r}>{amount(l.vat)}</td>
                <td className={r}>{amount(l.gross)}</td>
              </tr>
            ))}
          </tbody>
          <tfoot>
            <tr className="border-t border-line font-semibold">
              <th scope="row" colSpan={3} className="px-3 py-2 text-left">
                Total
              </th>
              <td className={r}>{amount(n.net)}</td>
              <td className={r}>{amount(n.vat)}</td>
              <td className={r} data-testid="credit-total">
                {amount(n.gross)}
              </td>
            </tr>
          </tfoot>
        </table>
      </div>
      {vatByCode(n.lines).length > 1 && (
        <p className="text-sm text-ink-subtle">
          VAT by code:{" "}
          {vatByCode(n.lines)
            .map((v) => `${v.code} ${amount(v.vat)}`)
            .join(" · ")}
        </p>
      )}
    </div>
  );
}

function Settlement({ n }: { n: CreditNote }) {
  const onAccount = cents(n.on_account);
  return (
    <div
      className="rounded-control border border-line bg-white px-4 py-3 text-sm"
      data-testid="settlement"
    >
      <p>
        Applied to {n.invoice_code}:{" "}
        <strong className="tabular-nums">KES {amount(n.applied ?? "0")}</strong>
      </p>
      <p>
        Kept on the customer&apos;s account:{" "}
        <strong className="tabular-nums">KES {amount(n.on_account ?? "0")}</strong>
        {onAccount > 0 && " · finance allocates it to a later invoice or refunds it"}
      </p>
      {n.entry_id && n.entry_code && (
        <p className="mt-1">
          Ledger entry{" "}
          <Link
            to="/finance/journals/$entryId"
            params={{ entryId: n.entry_id }}
            className="font-mono"
          >
            {n.entry_code}
          </Link>
        </p>
      )}
    </div>
  );
}

function Edit({ n, onDone }: { n: CreditNote; onDone: () => void }) {
  const access = creditAccess(useCurrentMe());
  const invoice = useInvoice(n.invoice_id);
  const update = useUpdateCreditNote();
  if (invoice.isPending) return <Loading />;
  if (invoice.error) return <ErrorNotice error={invoice.error} friendly={INVOICE_ERROR} />;
  return (
    <CreditForm
      invoice={invoice.data}
      reasons={reasonsFor(access)}
      start={{
        reason: n.reason,
        note: n.note,
        lines: n.lines.map((l) =>
          n.reason === "price_correction"
            ? { invoice_line_no: l.invoice_line_no, net: l.net }
            : { invoice_line_no: l.invoice_line_no, quantity: l.quantity },
        ),
      }}
      submitLabel="Save changes"
      pending={update.isPending}
      error={update.error}
      onCancel={onDone}
      onSubmit={(d) =>
        update.mutate({ id: n.id, expected_version: n.version, ...d }, { onSuccess: onDone })
      }
    />
  );
}

const SAYS: Record<CreditNoteStep, string> = {
  submit: "A director then approves it or sends it back.",
  approve:
    "It posts at once: it settles the invoice's balance and any rest stays on the customer's account.",
  send_back: "It goes back to whoever raised it with your comment.",
  cancel: "It is withdrawn and never posts.",
};

function StepDialog({
  n,
  step,
  onClose,
}: {
  n: CreditNote;
  step: CreditNoteStep;
  onClose: () => void;
}) {
  const move = useCreditNoteStep();
  const idem = useIdempotencyKey();
  const [comment, setComment] = useState("");
  const asks = step !== "submit";
  const required = step === "send_back" || step === "cancel";
  const errors =
    move.error instanceof ApiError && move.error.code === "VALIDATION_FAILED"
      ? fieldErrors(move.error.fields)
      : {};
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`${CREDIT_STEP_LABEL[step]}: KES ${amount(n.gross)} to ${n.customer_name}`}
      description={SAYS[step]}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          move.mutate(
            {
              id: n.id,
              step,
              expected_version: n.version,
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
            label={required ? "Why" : "Comment (optional)"}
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
            <ErrorNotice error={move.error} friendly={INVOICE_ERROR} />
          )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Back
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={move.isPending || (required && comment.trim() === "")}
          >
            {move.isPending && <Spinner />} {CREDIT_STEP_LABEL[step]}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
