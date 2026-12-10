//! The credit note form (design F4 new and edit; plan `finance` phase 7.8): the reason, what
//! happened, and per invoice line the units (damage, short delivery) or the VAT-exclusive amount
//! (price correction, finance only). The API refuses more than is left to credit on a line.

import { useState } from "react";
import { ApiError } from "../../../api/client";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { amount } from "../finance";
import {
  INVOICE_ERROR,
  REASON_LABEL,
  creditsUnits,
  type CreditReason,
  type Invoice,
} from "../invoices/invoices";
import type { CreditLine } from "../invoices/invoicesApi";

export interface CreditDraft {
  reason: CreditReason;
  note: string;
  lines: CreditLine[];
}

const MONEY = /^\d{1,12}(\.\d{1,2})?$/;

export function CreditForm({
  invoice,
  reasons,
  start,
  submitLabel,
  pending,
  error,
  onSubmit,
  onCancel,
}: {
  invoice: Invoice;
  reasons: CreditReason[];
  start?: CreditDraft;
  submitLabel: string;
  pending: boolean;
  error: ApiError | Error | null;
  onSubmit: (d: CreditDraft) => void;
  onCancel?: () => void;
}) {
  const [reason, setReason] = useState<CreditReason>(start?.reason ?? reasons[0]!);
  const [note, setNote] = useState(start?.note ?? "");
  const [values, setValues] = useState<Record<number, string>>(() =>
    Object.fromEntries(
      (start?.lines ?? []).map((l) => [l.invoice_line_no, String(l.quantity ?? l.net ?? "")]),
    ),
  );
  const [local, setLocal] = useState<Record<string, string>>({});
  const units = creditsUnits(reason);
  const api =
    error instanceof ApiError && error.code === "VALIDATION_FAILED"
      ? fieldErrors(error.fields)
      : {};
  const errors = { ...api, ...local };

  const lines = (): CreditLine[] =>
    invoice.lines
      .filter((l) => (values[l.line_no] ?? "").trim() !== "")
      .map((l) => {
        const v = values[l.line_no]!.trim();
        return units
          ? { invoice_line_no: l.line_no, quantity: Number(v) }
          : { invoice_line_no: l.line_no, net: v };
      });

  const check = (): Record<string, string> => {
    const e: Record<string, string> = {};
    if (!note.trim()) e.note = "Say what happened.";
    const chosen = lines();
    if (chosen.length === 0) e.lines = "Credit at least one line.";
    invoice.lines.forEach((l) => {
      const v = (values[l.line_no] ?? "").trim();
      if (!v) return;
      const at = chosen.findIndex((c) => c.invoice_line_no === l.line_no);
      const key = units ? `lines[${at}].quantity` : `lines[${at}].net`;
      if (units) {
        const n = Number(v);
        if (!Number.isInteger(n) || n <= 0) e[key] = "Whole units above 0.";
        else if (n > l.quantity) e[key] = `At most ${l.quantity} were invoiced.`;
      } else if (!MONEY.test(v) || Number(v) <= 0) e[key] = "An amount above 0, like 150.00.";
    });
    return e;
  };

  return (
    <form
      className="flex flex-col gap-4"
      noValidate
      onSubmit={(ev) => {
        ev.preventDefault();
        const e = check();
        setLocal(e);
        if (Object.keys(e).length === 0) onSubmit({ reason, note: note.trim(), lines: lines() });
      }}
    >
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1 text-sm font-semibold">Reason</legend>
        <div className="flex flex-wrap gap-3">
          {reasons.map((r) => (
            <label key={r} className="flex min-h-11 items-center gap-2 font-medium">
              <input
                type="radio"
                name="reason"
                className="size-5"
                checked={reason === r}
                onChange={() => {
                  setReason(r);
                  setValues({});
                }}
              />
              {REASON_LABEL[r]}
            </label>
          ))}
        </div>
        {reasons.length === 2 && (
          <p className="text-sm text-ink-subtle">A price correction is raised by finance.</p>
        )}
      </fieldset>
      <Field label="What happened" hint="Up to 1000 characters" error={errors.note}>
        {(f) => (
          <textarea
            {...f}
            rows={3}
            maxLength={1000}
            className={inputClass}
            value={note}
            onChange={(e) => setNote(e.target.value)}
          />
        )}
      </Field>
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1 text-sm font-semibold">
          {units ? "Units to credit, at the invoice's price" : "Amount to credit, before VAT (KES)"}
        </legend>
        {errors.lines && (
          <p role="alert" className="text-sm text-danger">
            {errors.lines}
          </p>
        )}
        <ul className="flex flex-col divide-y divide-line">
          {invoice.lines.map((l) => {
            const id = `credit-line-${l.line_no}`;
            const at = lines().findIndex((c) => c.invoice_line_no === l.line_no);
            const err =
              at < 0 ? undefined : (errors[`lines[${at}].quantity`] ?? errors[`lines[${at}].net`]);
            return (
              <li
                key={l.line_no}
                className="grid gap-2 py-2 sm:grid-cols-[1fr_10rem] sm:items-center"
              >
                <label htmlFor={id} className="text-sm">
                  <span className="font-semibold">{l.product_name}</span>{" "}
                  <span className="text-ink-subtle">
                    · {l.quantity} {l.unit_code} at {amount(l.unit_price)} · {l.tax_code}
                  </span>
                </label>
                <div>
                  <input
                    id={id}
                    inputMode={units ? "numeric" : "decimal"}
                    className={inputClass}
                    value={values[l.line_no] ?? ""}
                    aria-invalid={err ? true : undefined}
                    aria-describedby={err ? `${id}-error` : undefined}
                    onChange={(e) => setValues((v) => ({ ...v, [l.line_no]: e.target.value }))}
                  />
                  {err && (
                    <p id={`${id}-error`} className="mt-1 text-sm text-danger">
                      {err}
                    </p>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      </fieldset>
      {error && !(error instanceof ApiError && error.code === "VALIDATION_FAILED") && (
        <ErrorNotice error={error} friendly={INVOICE_ERROR} />
      )}
      <div className="flex flex-wrap justify-end gap-2">
        {onCancel && (
          <button type="button" className="btn btn-ghost" onClick={onCancel}>
            Back
          </button>
        )}
        <button type="submit" className="btn btn-primary" disabled={pending}>
          {pending && <Spinner />} {submitLabel}
        </button>
      </div>
    </form>
  );
}
