//! A customer's credit (plan `sales-customers` phase 2): the header strip (design S2 header:
//! limit, used, available, overdue), the Credit tab (S2e for everyone; for finance and the
//! director also CR2's exposure, age bands as recorded, balance history and limit history),
//! the limit request dialog (S4a) and the balance entry dialog. For a customer on the ledger,
//! finance readers also see the credit profile (F10b: payment behaviour, credit rules,
//! suggested limit, release, hold history); BD-51 decides who sees the detail.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Banknote, History, Landmark, Plus, Scale } from "lucide-react";
import { Suspense, useState, type ReactNode } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { financeAccess } from "../finance/finance";
import * as FinanceLazy from "../finance/lazy";
import { useCurrentMe } from "../me/MeContext";
import { formatDateTime } from "../products/labels";
import { Loading } from "../products/ProductsShell";
import { formatDate, localToday } from "../products/stockLabels";
import type { Customer } from "./api";
import {
  balanceBody,
  BANDS,
  bandsTotal,
  barTone,
  barWidth,
  checkBalance,
  checkLimitRequest,
  cleanAmount,
  CREDIT_ERROR,
  creditAccess,
  EMPTY_BALANCE,
  kes,
  limitChange,
  overBy,
  REQUEST_STATUS_LABEL,
  REQUEST_STATUS_TONE,
  type Ageing,
  type BalanceErrors,
  type BalanceForm,
  type CreditSummary,
  type LimitRequestErrors,
} from "./credit";
import {
  useBalances,
  useLimitRequests,
  useRecordBalance,
  useRequestLimit,
  type LimitRequest,
} from "./creditApi";

// ------------------------------------------------------------------- header strip

/** Design S2 header: limit, used, available and overdue in one row. */
/** The header's credit figures: from the summary, or the customer record until it loads. */
export function CreditStrip({ credit, walkIn }: { credit: CreditSummary; walkIn: boolean }) {
  if (credit.credit_limit == null && credit.balance == null) {
    return (
      <p className="text-sm text-ink-subtle">
        {walkIn ? "Cash only." : "No credit limit: cash only."}
        {credit.pending_limit_request && (
          <> A limit of {kes(credit.pending_limit_request.requested_limit)} is awaiting approval.</>
        )}
      </p>
    );
  }
  const over = overBy(credit);
  return (
    <dl
      aria-label="Credit"
      className="grid grid-cols-2 gap-x-6 gap-y-2 text-sm sm:flex sm:flex-wrap sm:items-baseline"
    >
      <Fig
        label="Credit limit"
        value={credit.credit_limit ? kes(credit.credit_limit) : "Cash only"}
      />
      <Fig label="Used" value={kes(credit.used)} />
      <Fig
        label="Available"
        value={credit.available == null ? "—" : kes(credit.available)}
        tone={over ? "text-danger" : undefined}
      />
      <Fig
        label="Overdue"
        value={kes(credit.overdue)}
        tone={credit.overdue !== "0.00" ? "text-warning" : undefined}
      />
      {over && (
        <p className="col-span-2 font-semibold text-danger">Over the limit by {kes(over)}</p>
      )}
      {credit.pending_limit_request && (
        <p className="col-span-2 text-ink-subtle">
          New limit {kes(credit.pending_limit_request.requested_limit)} awaiting approval (
          {credit.pending_limit_request.code})
        </p>
      )}
    </dl>
  );
}

function Fig({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="min-w-0">
      <dt className="text-xs font-semibold text-ink-subtle">{label}</dt>
      <dd className={clsx("font-bold text-ink tabular-nums", tone)}>{value}</dd>
    </div>
  );
}

/** The list's "used / limit" bar (design S1). */
export function UsedBar({ credit }: { credit: CreditSummary }) {
  if (credit.credit_limit == null) return null;
  return (
    <span
      aria-hidden
      className="mt-1 block h-1.5 w-full min-w-20 overflow-hidden rounded-full bg-line/70"
    >
      <span
        className={clsx("block h-full rounded-full", barTone(credit))}
        style={{ width: `${barWidth(credit)}%` }}
      />
    </span>
  );
}

// ------------------------------------------------------------------- tab

export function CreditTab({
  customer: c,
  statusControls,
}: {
  customer: Customer;
  /** Hold and release buttons, from the customer page (design CR2 "Hold / release"). */
  statusControls?: ReactNode;
}) {
  const me = useCurrentMe();
  const access = creditAccess(me);
  const credit = c.credit;
  const [requesting, setRequesting] = useState(false);
  const [recording, setRecording] = useState(false);
  const pending = credit.pending_limit_request;
  // Design F10b: the credit profile from the ledger, for finance readers.
  const profile = credit.balance_from_ledger && financeAccess(me).read;

  return (
    <div className="flex flex-col gap-5">
      <section aria-labelledby="limit-heading" className="glass px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <h2 id="limit-heading" className="flex items-center gap-2 text-xl font-bold">
            <Scale aria-hidden className="size-5 text-brand-600" /> Credit limit
          </h2>
          <div className="flex flex-wrap gap-2">
            {access.manage && !pending && c.customer_type !== "walk_in" && (
              <button type="button" className="btn btn-outline" onClick={() => setRequesting(true)}>
                Request new limit
              </button>
            )}
            {access.manage && !credit.balance_from_ledger && (
              <button type="button" className="btn btn-outline" onClick={() => setRecording(true)}>
                <Plus aria-hidden className="size-4" /> Record balance
              </button>
            )}
          </div>
        </div>
        <dl className="mt-4 grid grid-cols-2 gap-4 sm:grid-cols-4">
          <Fig
            label="Current limit"
            value={credit.credit_limit ? kes(credit.credit_limit) : "Cash only"}
          />
          <Fig
            label={
              credit.balance_as_of
                ? `Used (balance as of ${formatDate(credit.balance_as_of)})`
                : "Used"
            }
            value={kes(credit.used)}
          />
          <Fig
            label="Available"
            value={credit.available == null ? "—" : kes(credit.available)}
            tone={credit.over_limit ? "text-danger" : undefined}
          />
          <Fig label="Overdue" value={kes(credit.overdue)} />
        </dl>
        <p className="mt-3 text-sm text-ink-subtle">
          {credit.balance_from_ledger
            ? `Used = ledger balance ${kes(credit.balance ?? "0.00")} from posted entries + confirmed orders not yet invoiced ${kes(credit.open_orders)}. Recorded balances no longer apply to this customer.`
            : `Used = latest recorded balance ${kes(credit.balance ?? "0.00")} + confirmed orders not yet invoiced ${kes(credit.open_orders)}.`}{" "}
          Orders arrive with the sales orders slice.
        </p>
        {pending && (
          <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-control bg-warning-50 px-4 py-3 text-sm">
            <p className="text-ink">
              <span className="font-semibold">Pending request {pending.code}:</span>{" "}
              {credit.credit_limit ? kes(credit.credit_limit) : "cash only"} →{" "}
              {kes(pending.requested_limit)}. The current limit stays until it is approved.
            </p>
            {access.detail && (
              <Link
                to="/customers/credit/requests/$requestId"
                params={{ requestId: pending.id }}
                className="btn btn-outline"
              >
                Open approval
              </Link>
            )}
          </div>
        )}
      </section>

      {access.detail ? (
        <>
          <Ageing credit={credit} />
          {profile && (
            <Suspense fallback={<Loading label="Loading the credit profile…" />}>
              <FinanceLazy.CreditProfilePanel customer={c} />
            </Suspense>
          )}
          {statusControls && !(profile && c.status === "on_hold") && (
            <section aria-labelledby="hold-heading" className="glass px-5 py-5 sm:px-7">
              <h2 id="hold-heading" className="text-xl font-bold">
                Hold or release
              </h2>
              <p className="mt-1 text-sm text-ink-subtle">
                On hold: new orders can be saved as drafts but not confirmed. Every change needs a
                reason.
              </p>
              <div className="mt-3 flex flex-wrap gap-2">{statusControls}</div>
            </section>
          )}
          <LimitHistory customerId={c.id} />
          <BalanceHistory customerId={c.id} />
          {!profile && (
            <p className="text-sm text-ink-subtle">
              {credit.balance_from_ledger
                ? "Payment behaviour, the credit rules and a suggested limit are for finance readers."
                : "Payment behaviour, the credit rules and a suggested limit appear once the customer has posted invoices."}
            </p>
          )}
        </>
      ) : (
        <p className="text-sm text-ink-subtle">
          Age bands and the balance and limit history are for finance and the director.
        </p>
      )}

      {requesting && <LimitRequestDialog customer={c} onClose={() => setRequesting(false)} />}
      {recording && <BalanceDialog customer={c} onClose={() => setRecording(false)} />}
    </div>
  );
}

function Ageing({ credit }: { credit: CreditSummary }) {
  return (
    <section aria-labelledby="ageing-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="ageing-heading" className="flex items-center gap-2 text-xl font-bold">
        <Landmark aria-hidden className="size-5 text-brand-600" /> Ageing of the balance
      </h2>
      {credit.ageing == null || credit.balance == null ? (
        <p className="mt-2 text-sm text-ink-subtle">
          No balance recorded yet. Record one by hand or upload a balance file.
        </p>
      ) : (
        <>
          <p className="mt-1 text-sm text-ink-subtle">
            {credit.balance_from_ledger
              ? `From posted entries on ${formatDate(credit.balance_as_of ?? "")}: balance ${kes(credit.balance)}. Open invoices by days past due; payments on account lower the balance only.`
              : `As recorded on ${formatDate(credit.balance_as_of ?? "")}: balance ${kes(credit.balance)}. Days past due.`}
          </p>
          <AgeingTable ageing={credit.ageing} />
        </>
      )}
    </section>
  );
}

export function AgeingTable({ ageing }: { ageing: Ageing }) {
  return (
    <div className="mt-3 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[30rem] border-collapse text-sm">
        <caption className="sr-only">Age bands</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr>
            {BANDS.map((b) => (
              <th key={b.key} scope="col" className="px-3 py-2 text-right">
                {b.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          <tr>
            {BANDS.map((b) => (
              <td
                key={b.key}
                className={clsx(
                  "px-3 py-2.5 text-right tabular-nums",
                  b.key !== "not_due" && ageing[b.key] !== "0.00" && "font-semibold text-warning",
                )}
              >
                {ageing[b.key] === "0.00" ? "—" : kes(ageing[b.key])}
              </td>
            ))}
          </tr>
        </tbody>
      </table>
    </div>
  );
}

function LimitHistory({ customerId }: { customerId: string }) {
  const requests = useLimitRequests({ customer_id: customerId });
  const items = requests.data?.items ?? [];
  return (
    <section aria-labelledby="limit-history-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="limit-history-heading" className="flex items-center gap-2 text-xl font-bold">
        <History aria-hidden className="size-5 text-brand-600" /> Limit history
      </h2>
      {requests.isPending ? (
        <Loading />
      ) : requests.error ? (
        <ErrorNotice error={requests.error} friendly={CREDIT_ERROR} />
      ) : items.length === 0 ? (
        <p className="mt-2 text-sm text-ink-subtle">No limit requests yet.</p>
      ) : (
        <div className="mt-3 overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[44rem] border-collapse text-sm">
            <caption className="sr-only">Limit requests</caption>
            <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
              <tr>
                <th className="px-3 py-2">Request</th>
                <th className="px-3 py-2">When · who</th>
                <th className="px-3 py-2 text-right">Old</th>
                <th className="px-3 py-2 text-right">New</th>
                <th className="px-3 py-2">Reason</th>
                <th className="px-3 py-2">Decision</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {items.map((r) => (
                <tr key={r.id}>
                  <td className="px-3 py-2.5">
                    <Link
                      to="/customers/credit/requests/$requestId"
                      params={{ requestId: r.id }}
                      className="link"
                    >
                      {r.code}
                    </Link>
                  </td>
                  <td className="px-3 py-2.5">
                    {formatDateTime(r.requested_at)} · {r.requested_by_name}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">
                    {r.current_limit ? kes(r.current_limit) : "—"}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{kes(r.requested_limit)}</td>
                  <td className="max-w-64 px-3 py-2.5">{r.reason}</td>
                  <td className="px-3 py-2.5">
                    <RequestStatusPill status={r.status} />
                    {r.decided_by_name && (
                      <span className="mt-0.5 block text-xs text-ink-subtle">
                        {r.decided_by_name}
                      </span>
                    )}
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

function BalanceHistory({ customerId }: { customerId: string }) {
  const balances = useBalances(customerId, true);
  const items = balances.data?.items ?? [];
  return (
    <section aria-labelledby="balance-history-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="balance-history-heading" className="flex items-center gap-2 text-xl font-bold">
        <Banknote aria-hidden className="size-5 text-brand-600" /> Balances recorded
      </h2>
      {balances.isPending ? (
        <Loading />
      ) : balances.error ? (
        <ErrorNotice error={balances.error} friendly={CREDIT_ERROR} />
      ) : items.length === 0 ? (
        <p className="mt-2 text-sm text-ink-subtle">No balances recorded yet.</p>
      ) : (
        <div className="mt-3 overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[40rem] border-collapse text-sm">
            <caption className="sr-only">Balances recorded, the one in force first</caption>
            <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
              <tr>
                <th className="px-3 py-2">As of</th>
                <th className="px-3 py-2 text-right">Balance</th>
                <th className="px-3 py-2 text-right">Overdue</th>
                <th className="px-3 py-2">Source</th>
                <th className="px-3 py-2">Recorded</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {items.map((b, i) => (
                <tr key={b.id} className={clsx(i === 0 && "bg-brand-50/40")}>
                  <td className="px-3 py-2.5 whitespace-nowrap">
                    {formatDate(b.as_of)}
                    {i === 0 && <span className="ml-2 text-xs text-brand-700">in force</span>}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{kes(b.balance)}</td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{kes(b.overdue)}</td>
                  <td className="px-3 py-2.5">
                    {b.source === "upload" ? (
                      b.upload_run_id ? (
                        <Link
                          to="/customers/credit/uploads"
                          search={{ run: b.upload_run_id }}
                          className="link"
                        >
                          File upload
                        </Link>
                      ) : (
                        "File upload"
                      )
                    ) : (
                      "Typed in"
                    )}
                    {b.note && <span className="block text-xs text-ink-subtle">{b.note}</span>}
                  </td>
                  <td className="px-3 py-2.5">
                    {b.recorded_by_name} · {formatDateTime(b.recorded_at)}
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

export function RequestStatusPill({ status }: { status: LimitRequest["status"] }) {
  return (
    <span className={clsx("chip shrink-0 px-2.5 py-0.5 text-xs", REQUEST_STATUS_TONE[status])}>
      {REQUEST_STATUS_LABEL[status]}
    </span>
  );
}

// ------------------------------------------------------------------- dialogs

/** Design S4a: request a new limit with a reason; the director approves. */
export function LimitRequestDialog({
  customer: c,
  initial,
  onClose,
}: {
  customer: Customer;
  /** Prefilled, e.g. from the credit profile's suggested limit (F10b). */
  initial?: { requested_limit: string; reason: string };
  onClose: () => void;
}) {
  const request = useRequestLimit(c.id);
  const { key, renew } = useIdempotencyKey();
  const [form, setForm] = useState(initial ?? { requested_limit: "", reason: "" });
  const [errors, setErrors] = useState<LimitRequestErrors>({});
  const current = c.credit.credit_limit ?? null;
  const typed = cleanAmount(form.requested_limit);
  const change = typed && !errors.requested_limit ? limitChange(current, typed) : "";

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Request new credit limit"
      description={`${c.name} · ${c.code}`}
    >
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          const found = checkLimitRequest(form, current);
          setErrors(found);
          if (Object.keys(found).length > 0) return;
          request.mutate(
            { body: { requested_limit: typed, reason: form.reason.trim() }, key: key() },
            {
              onSuccess: () => {
                renew();
                onClose();
              },
              // A refused request is a finished intent; a new try gets a new key.
              onError: (err) => {
                if (err.status >= 400 && err.status < 500) renew();
              },
            },
          );
        }}
      >
        <dl className="grid grid-cols-2 gap-3 text-sm">
          <Fig label="Current limit" value={current ? kes(current) : "Cash only"} />
          <Fig label="Used" value={kes(c.credit.used)} />
        </dl>
        <Field label="New limit (KES)" error={errors.requested_limit} hint={change || undefined}>
          {(p) => (
            <input
              {...p}
              inputMode="decimal"
              className={inputClass}
              value={form.requested_limit}
              onChange={(e) => {
                setForm((f) => ({ ...f, requested_limit: e.target.value }));
                setErrors((x) => ({ ...x, requested_limit: undefined }));
              }}
            />
          )}
        </Field>
        <Field label="Reason (required)" error={errors.reason}>
          {(p) => (
            <textarea
              {...p}
              className={clsx(inputClass, "min-h-24 py-2")}
              value={form.reason}
              maxLength={1000}
              onChange={(e) => {
                setForm((f) => ({ ...f, reason: e.target.value }));
                setErrors((x) => ({ ...x, reason: undefined }));
              }}
            />
          )}
        </Field>
        <p className="text-sm text-ink-subtle">
          Goes to a director for approval. The current limit stays until it is approved.
        </p>
        <ErrorNotice error={request.error} friendly={CREDIT_ERROR} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={request.isPending}>
            {request.isPending ? <Spinner /> : null} Send for approval
          </button>
        </div>
      </form>
    </Dialog>
  );
}

/** Finance types a customer's balance from the current system: the bands make the balance. */
export function BalanceDialog({
  customer: c,
  onClose,
}: {
  customer: Customer;
  onClose: () => void;
}) {
  const record = useRecordBalance(c.id);
  const { key, renew } = useIdempotencyKey();
  const today = localToday();
  const [form, setForm] = useState<BalanceForm>({ as_of: today, ...EMPTY_BALANCE });
  const [errors, setErrors] = useState<BalanceErrors>({});
  const total = bandsTotal(form);
  const set = (k: keyof BalanceForm, v: string) => {
    setForm((f) => ({ ...f, [k]: v }));
    setErrors((x) => ({ ...x, [k]: undefined }));
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Record balance"
      description={`${c.name} · ${c.code}. From the current accounts system, until Medina keeps invoices.`}
    >
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          const found = checkBalance(form, today);
          setErrors(found);
          if (Object.keys(found).length > 0) return;
          record.mutate(
            { body: balanceBody(form), key: key() },
            {
              onSuccess: () => {
                renew();
                onClose();
              },
              onError: (err) => {
                if (err.status >= 400 && err.status < 500) renew();
              },
            },
          );
        }}
      >
        <Field label="Balance as of" error={errors.as_of}>
          {(p) => (
            <input
              {...p}
              type="date"
              max={today}
              className={inputClass}
              value={form.as_of}
              onChange={(e) => set("as_of", e.target.value)}
            />
          )}
        </Field>
        <fieldset>
          <legend className="mb-1.5 text-sm font-semibold text-ink">
            Amounts by days past due (KES)
          </legend>
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
            {BANDS.map((b) => (
              <Field key={b.key} label={b.label} error={errors[b.key]}>
                {(p) => (
                  <input
                    {...p}
                    inputMode="decimal"
                    placeholder="0.00"
                    className={inputClass}
                    value={form[b.key]}
                    onChange={(e) => set(b.key, e.target.value)}
                  />
                )}
              </Field>
            ))}
          </div>
        </fieldset>
        <p className="text-sm font-semibold" aria-live="polite">
          Balance: {total == null ? "—" : kes(total)}
        </p>
        <Field label="Note (optional)" error={errors.note}>
          {(p) => (
            <input
              {...p}
              className={inputClass}
              maxLength={500}
              value={form.note}
              onChange={(e) => set("note", e.target.value)}
            />
          )}
        </Field>
        <ErrorNotice error={record.error} friendly={CREDIT_ERROR} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={record.isPending}>
            {record.isPending ? <Spinner /> : null} Record balance
          </button>
        </div>
      </form>
    </Dialog>
  );
}
