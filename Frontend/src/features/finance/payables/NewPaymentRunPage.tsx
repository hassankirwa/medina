//! Finance → Payment runs → Propose a run (design P3, first step; plan `finance` phase 4.4):
//! the posted bills still owed by a date, grouped by supplier, each paid in full; the bank or
//! M-Pesa account that pays and the pay date. Bills already on an open run are left out.

import { useNavigate } from "@tanstack/react-router";
import { Send } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { useFinanceJournals } from "../api";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { endOfWeek } from "./bills";
import { RUN_ERROR, bySupplier, runAccess, runCount, sum } from "./runs";
import { usePayableBills, useProposeRun } from "./runsApi";

const DATE = /^\d{4}-\d{2}-\d{2}$/;

export function NewPaymentRunPage() {
  const access = runAccess(useCurrentMe());
  const navigate = useNavigate();
  const journals = useFinanceJournals(access.manage);
  const [journal, setJournal] = useState("");
  const [payDate, setPayDate] = useState(localToday());
  const [dueBy, setDueBy] = useState(endOfWeek(localToday()));
  const [note, setNote] = useState("");
  // Bills left out of the run; every bill due is in by default.
  const [left, setLeft] = useState<string[]>([]);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const bills = usePayableBills(dueBy, access.manage);
  const propose = useProposeRun();
  const key = useIdempotencyKey();

  const crumbs = [{ label: "Payment runs", to: "/finance/payment-runs" }, { label: "Propose" }];
  if (!access.manage)
    return (
      <FinanceShell tab="bills" crumbs={crumbs}>
        <NoAccess what="proposing payment runs" />
      </FinanceShell>
    );

  const payFrom = (journals.data ?? []).filter(
    (j) => j.active && (j.kind === "bank" || j.kind === "mpesa"),
  );
  const chosen = journal || payFrom.find((j) => j.kind === "bank")?.id || "";
  const due = bills.data ?? [];
  const picked = due.filter((b) => !left.includes(b.bill_id));
  const groups = bySupplier(picked);
  const total = sum(picked.map((b) => b.balance_due));

  const submit = () => {
    const e: Record<string, string> = {};
    if (!chosen) e.journal_id = "Choose the account that pays.";
    if (!DATE.test(payDate)) e.pay_date = "A date such as 2026-12-18.";
    if (!DATE.test(dueBy)) e.due_by = "A date such as 2026-12-18.";
    if (picked.length === 0) e.bill_ids = "Tick at least one bill.";
    setErrors(e);
    if (Object.keys(e).length) return;
    propose.mutate(
      {
        key: key.key(),
        journal_id: chosen,
        pay_date: payDate,
        due_by: dueBy,
        bill_ids: picked.map((b) => b.bill_id),
        note: note.trim() || null,
      },
      {
        onSuccess: (run) => {
          key.renew();
          void navigate({ to: "/finance/payment-runs/$runId", params: { runId: run.id } });
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) key.renew();
          if (err.code === "VALIDATION_FAILED") setErrors(fieldErrors(err.fields));
        },
      },
    );
  };

  return (
    <FinanceShell tab="bills" crumbs={crumbs}>
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Propose a payment run
          </h1>
          <p className="mt-1 text-ink-subtle">
            Every posted bill still owed by the date is in, each for what it still owes. Untick a
            bill to leave it for a later run. The director approves the run before it is paid.
          </p>
        </header>

        <section
          aria-labelledby="pay-heading"
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
        >
          <h2 id="pay-heading" className="text-xl font-bold">
            How and when
          </h2>
          <div className="grid gap-4 sm:grid-cols-3">
            <SelectField
              label="Pay from"
              value={chosen}
              placeholder={payFrom.length ? undefined : "No bank or M-Pesa journal"}
              options={payFrom.map((j) => ({ value: j.id, label: j.name }))}
              onChange={setJournal}
              error={errors.journal_id}
            />
            <Field label="Pay date" error={errors.pay_date}>
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={payDate}
                  onChange={(e) => setPayDate(e.target.value)}
                />
              )}
            </Field>
            <Field label="Bills due by" error={errors.due_by}>
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={dueBy}
                  onChange={(e) => {
                    setDueBy(e.target.value);
                    setLeft([]);
                  }}
                />
              )}
            </Field>
          </div>
        </section>

        <section
          aria-labelledby="due-heading"
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
        >
          <h2 id="due-heading" className="text-xl font-bold">
            Bills due by {DATE.test(dueBy) ? formatDate(dueBy) : "…"}
          </h2>
          {errors.bill_ids && (
            <p role="alert" className="text-sm text-danger">
              {errors.bill_ids}
            </p>
          )}
          {bills.isPending ? (
            <Loading label="Loading bills…" />
          ) : bills.error ? (
            <ErrorNotice error={bills.error} friendly={RUN_ERROR} />
          ) : due.length === 0 ? (
            <p>
              No posted bill is owed by this date, or every one is already on a run. Bills with open
              differences post first.
            </p>
          ) : (
            bySupplier(due).map((g) => (
              <fieldset key={g.supplier_id} className="flex flex-col gap-2">
                <legend className="mb-1 font-semibold text-ink">{g.supplier_name}</legend>
                {g.bills.map((b) => (
                  <label
                    key={b.bill_id}
                    className="flex items-start gap-3 rounded-control border border-line p-3"
                  >
                    <input
                      type="checkbox"
                      className="mt-1 size-5"
                      checked={!left.includes(b.bill_id)}
                      onChange={(e) =>
                        setLeft(
                          e.target.checked
                            ? left.filter((x) => x !== b.bill_id)
                            : [...left, b.bill_id],
                        )
                      }
                    />
                    <span className="flex min-w-0 flex-1 flex-wrap justify-between gap-x-4">
                      <span>
                        <span className="font-semibold">{b.code}</span> · invoice{" "}
                        {b.supplier_invoice}
                        <span className="block text-sm text-ink-subtle">
                          Due {formatDate(b.due_date)}
                        </span>
                      </span>
                      <span className="font-semibold tabular-nums">
                        KES {amount(b.balance_due)}
                      </span>
                    </span>
                  </label>
                ))}
              </fieldset>
            ))
          )}
          <p className="flex flex-wrap justify-between gap-2 border-t border-line pt-3 text-lg">
            <span>{runCount(groups.length, picked.length)}</span>
            <b className="tabular-nums">Total KES {amount(total)}</b>
          </p>
          <Field label="Note for the approver" hint="Optional.">
            {(p) => (
              <textarea
                {...p}
                maxLength={1000}
                className={`${inputClass} min-h-20 py-2`}
                value={note}
                onChange={(e) => setNote(e.target.value)}
              />
            )}
          </Field>
          <ErrorNotice
            error={propose.error?.code === "VALIDATION_FAILED" ? null : propose.error}
            friendly={RUN_ERROR}
          />
          <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
            <button
              type="button"
              className="btn btn-outline"
              onClick={() => void navigate({ to: "/finance/payment-runs" })}
            >
              Cancel
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={propose.isPending}
              onClick={submit}
            >
              {propose.isPending ? (
                <Spinner className="size-5" />
              ) : (
                <Send aria-hidden className="size-5" />
              )}
              Send for approval
            </button>
          </div>
        </section>
      </div>
    </FinanceShell>
  );
}
