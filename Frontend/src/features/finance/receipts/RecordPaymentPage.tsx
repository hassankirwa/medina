//! Finance → Payments → Record payment (designs F5, F5s; plan `finance` phase 5.3). Finance
//! records money from a customer: method, amount, date and reference (M-Pesa code, bank
//! reference or cheque number, warned live when already recorded), an optional withholding
//! certificate that settles part of an invoice like a payment, and the allocation: oldest
//! invoice first, editable; what is left stays on account. The Accounting panel shows the entry
//! saving will post. Nothing is a float: amounts are worked in whole cents.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { AlertTriangle, RotateCcw, Save } from "lucide-react";
import { useMemo, useState, type FormEvent } from "react";
import { ApiError } from "../../../api/client";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { CheckboxField, Field, SelectField, TextField, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCustomer } from "../../customers/api";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { useFinanceAccounts } from "../api";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { CustomerPicker, type PickedCustomer } from "./CustomerPicker";
import { AccountingPanel, ReceiptsNav } from "./parts";
import {
  METHODS,
  METHOD_LABEL,
  PAYMENT_ERROR,
  REFERENCE_LABEL,
  allocationsOf,
  checkAllocation,
  cents,
  isAmount,
  minus,
  normalizeAmount,
  oldestFirst,
  overdueLabel,
  paymentAccess,
  plus,
  previewLines,
} from "./payments";
import {
  useBranchPaymentAccounts,
  usePaymentsByReference,
  useRecordPayment,
  useCustomerOpen,
  type OpenInvoice,
  type Payment,
  type PaymentMethod,
} from "./paymentsApi";

export function RecordPaymentPage({ customer: presetId }: { customer?: string } = {}) {
  const access = paymentAccess(useCurrentMe());
  return (
    <FinanceShell
      tab="payments"
      crumbs={[{ label: "Payments", to: "/finance/payments" }, { label: "Record payment" }]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <ReceiptsNav current="record" />
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Record payment</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            Money received from a customer. It is allocated to the oldest invoice first; change the
            amounts if the customer says which invoices it pays. What is left stays on account.
          </p>
        </header>
        {access.manage ? (
          <PaymentForm presetId={presetId} />
        ) : (
          <p className="glass px-5 py-5 sm:px-7">Finance records payments. You can read them.</p>
        )}
      </div>
    </FinanceShell>
  );
}

function PaymentForm({ presetId }: { presetId?: string }) {
  const navigate = useNavigate();
  const me = useCurrentMe();
  const today = localToday();
  const record = useRecordPayment();
  const intent = useIdempotencyKey();
  const accounts = useFinanceAccounts();

  const [customer, setCustomer] = useState<PickedCustomer | null>(null);
  // Opened from a customer's Account tab: that customer, once loaded.
  const preset = useCustomer(presetId ?? "", !!presetId);
  const [presetTaken, setPresetTaken] = useState(false);
  if (!presetTaken && preset.data) {
    setPresetTaken(true);
    const c = preset.data;
    setCustomer({ id: c.id, code: c.code, name: c.name, home_branch_id: c.home_branch_id ?? null });
  }
  const [method, setMethod] = useState<PaymentMethod>("mpesa");
  const [money, setMoney] = useState("");
  const [date, setDate] = useState(today);
  const [reference, setReference] = useState("");
  const [paidBy, setPaidBy] = useState("");
  const [chequeBank, setChequeBank] = useState("");
  const [chequeDate, setChequeDate] = useState("");
  const [withholding, setWithholding] = useState(false);
  const [wNumber, setWNumber] = useState("");
  const [wDate, setWDate] = useState(today);
  const [wAmount, setWAmount] = useState("");
  const [note, setNote] = useState("");
  const [branchId, setBranchId] = useState("");
  const [typed, setTyped] = useState<Record<string, string> | null>(null);
  const [confirmDuplicate, setConfirmDuplicate] = useState(false);
  const [missing, setMissing] = useState<Record<string, string>>({});

  const open = useCustomerOpen(customer?.id ?? null);
  const invoices = useMemo(() => open.data?.invoices ?? [], [open.data]);
  const amountText = normalizeAmount(money) ?? "0.00";
  const certificate = withholding ? (normalizeAmount(wAmount) ?? "0.00") : "0.00";
  const total = plus(amountText, certificate);
  // Oldest first until the allocation is changed by hand.
  const allocation = typed ?? oldestFirst(total, invoices);
  const check = checkAllocation(total, invoices, allocation);
  const owed = open.data?.owed ?? "0.00";
  const matchedTo = invoices.filter((i) => cents(allocation[i.line_id] || "0") > 0n).length;

  const dupes = usePaymentsByReference(method === "cash" ? "" : reference);
  const earlier = (dupes.data ?? []).find((p) => p.status !== "reversed");

  const serverErrors =
    record.error instanceof ApiError && record.error.code === "VALIDATION_FAILED"
      ? fieldErrors(record.error.fields)
      : {};
  const errors = { ...serverErrors, ...missing };
  const duplicateRefused =
    record.error instanceof ApiError && record.error.code === "DUPLICATE_REFERENCE";

  const changed = () => {
    intent.renew();
    setMissing({});
    if (record.error) record.reset();
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const m: Record<string, string> = {};
    if (!customer) m.customer_id = "Choose the customer.";
    if (!isAmount(money) || cents(amountText) <= 0n) m.amount = "Type the amount received.";
    if (method !== "cash" && !reference.trim())
      m.reference = `Type the ${REFERENCE_LABEL[method]?.toLowerCase()}.`;
    if (method === "cheque" && !chequeBank.trim()) m.cheque_bank = "Say which bank.";
    if (withholding) {
      if (!wNumber.trim()) m.withholding_number = "Type the certificate number.";
      if (!isAmount(wAmount) || cents(certificate) <= 0n)
        m.withholding_amount = "Type the amount on the certificate.";
    }
    if (check.over || Object.keys(check.errors).length > 0)
      m.allocations = "The allocation is more than the payment or than an invoice owes.";
    if ((earlier || duplicateRefused) && !confirmDuplicate)
      m.confirm_duplicate = "Tick this if it really is a different payment.";
    setMissing(m);
    if (Object.keys(m).length > 0 || !customer) return;
    record.mutate(
      {
        key: intent.key(),
        body: {
          customer_id: customer.id,
          branch_id: branchId || null,
          method,
          date,
          amount: amountText,
          reference: method === "cash" ? null : reference.trim(),
          paid_by: paidBy.trim() || null,
          cheque_bank: method === "cheque" ? chequeBank.trim() : null,
          cheque_date: method === "cheque" && chequeDate ? chequeDate : null,
          withholding_number: withholding ? wNumber.trim() : null,
          withholding_date: withholding ? wDate : null,
          withholding_amount: withholding ? certificate : null,
          note: note.trim() || null,
          allocations: typed ? allocationsOf(invoices, typed) : null,
          at_counter: false,
          confirm_duplicate: confirmDuplicate,
        },
      },
      {
        onSuccess: (p) => {
          intent.renew();
          void navigate({ to: "/finance/payments", search: { payment: p.id } });
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) intent.renew();
        },
      },
    );
  };

  const branchOptions = me.branches.map((b) => ({ value: b.branch.id, label: b.branch.name }));

  return (
    <form
      onSubmit={submit}
      noValidate
      className="grid gap-5 lg:grid-cols-[minmax(0,5fr)_minmax(0,6fr)]"
    >
      <div className="flex min-w-0 flex-col gap-5">
        <section
          aria-labelledby="payment-heading"
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
        >
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <h2 id="payment-heading" className="text-xl font-bold">
              Payment
            </h2>
            <span className="text-sm text-ink-subtle">Receipt number given on save</span>
          </div>
          <CustomerPicker
            value={customer}
            error={errors.customer_id}
            onChange={(c) => {
              setCustomer(c);
              setTyped(null);
              changed();
            }}
          />
          <fieldset className="flex flex-col gap-1.5">
            <legend className="mb-1.5 text-sm font-semibold text-ink">Method</legend>
            <div className="flex flex-wrap gap-2">
              {METHODS.map((m) => (
                <label
                  key={m}
                  className={clsx(
                    "inline-flex min-h-11 cursor-pointer items-center rounded-control border px-4 text-sm font-semibold",
                    method === m
                      ? "border-brand-600 bg-brand-50 text-brand-700"
                      : "border-line bg-white text-ink",
                  )}
                >
                  <input
                    type="radio"
                    name="method"
                    value={m}
                    className="sr-only"
                    checked={method === m}
                    onChange={() => {
                      setMethod(m);
                      setConfirmDuplicate(false);
                      changed();
                    }}
                  />
                  {METHOD_LABEL[m]}
                </label>
              ))}
            </div>
          </fieldset>
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField
              label="Amount (KES)"
              inputMode="decimal"
              value={money}
              error={errors.amount}
              placeholder="0.00"
              onChange={(v) => {
                setMoney(v);
                changed();
              }}
            />
            <Field label="Date" error={errors.date}>
              {(p) => (
                <input
                  {...p}
                  type="date"
                  max={today}
                  className={inputClass}
                  value={date}
                  onChange={(e) => {
                    setDate(e.target.value);
                    changed();
                  }}
                />
              )}
            </Field>
            {REFERENCE_LABEL[method] && (
              <TextField
                label={REFERENCE_LABEL[method]!}
                value={reference}
                error={errors.reference}
                onChange={(v) => {
                  setReference(v);
                  setConfirmDuplicate(false);
                  changed();
                }}
              />
            )}
            <TextField
              label="Paid by"
              hint="Optional: who paid, or the M-Pesa sender"
              value={paidBy}
              onChange={(v) => {
                setPaidBy(v);
                changed();
              }}
            />
            {method === "cheque" && (
              <>
                <TextField
                  label="Bank"
                  value={chequeBank}
                  error={errors.cheque_bank}
                  placeholder="KCB"
                  onChange={(v) => {
                    setChequeBank(v);
                    changed();
                  }}
                />
                <Field label="Cheque date" error={errors.cheque_date}>
                  {(p) => (
                    <input
                      {...p}
                      type="date"
                      className={inputClass}
                      value={chequeDate}
                      onChange={(e) => {
                        setChequeDate(e.target.value);
                        changed();
                      }}
                    />
                  )}
                </Field>
              </>
            )}
            <SelectField
              label="Branch"
              value={branchId}
              placeholder="The customer's home branch"
              options={branchOptions}
              error={errors.branch_id}
              onChange={(v) => {
                setBranchId(v);
                changed();
              }}
            />
          </div>
          <ReceivingAccount
            branchId={branchId || customer?.home_branch_id || null}
            method={method}
          />
          {method === "cheque" && (
            <p className="text-sm text-ink-subtle">
              Cheques are allocated when recorded. If one bounces, reverse the payment: its invoices
              open again.
            </p>
          )}
          {(earlier || duplicateRefused) && (
            <Duplicate
              earlier={earlier}
              message={duplicateRefused ? record.error?.message : undefined}
              reference={reference}
              confirmed={confirmDuplicate}
              error={errors.confirm_duplicate}
              onConfirm={(v) => {
                setConfirmDuplicate(v);
                changed();
              }}
            />
          )}

          <details
            open={withholding}
            onToggle={(e) => setWithholding((e.target as HTMLDetailsElement).open)}
            className="rounded-control border border-line bg-white/70 px-4 py-3"
          >
            <summary className="cursor-pointer font-semibold">
              Withholding certificate{" "}
              <span className="font-normal text-ink-subtle">
                optional · settles part of an invoice like a payment
              </span>
            </summary>
            <p className="mt-2 text-sm text-ink-subtle">
              Some customers, such as government facilities, withhold part of the VAT and pay the
              rest. The certificate is matched to the invoice like a payment.
            </p>
            <div className="mt-3 grid gap-4 sm:grid-cols-3">
              <TextField
                label="Certificate no."
                value={wNumber}
                error={errors.withholding_number}
                onChange={(v) => {
                  setWNumber(v);
                  changed();
                }}
              />
              <Field label="Certificate date" error={errors.withholding_date}>
                {(p) => (
                  <input
                    {...p}
                    type="date"
                    max={today}
                    className={inputClass}
                    value={wDate}
                    onChange={(e) => {
                      setWDate(e.target.value);
                      changed();
                    }}
                  />
                )}
              </Field>
              <TextField
                label="Amount withheld (KES)"
                inputMode="decimal"
                value={wAmount}
                error={errors.withholding_amount}
                onChange={(v) => {
                  setWAmount(v);
                  changed();
                }}
              />
            </div>
          </details>

          <Field label="Note" hint="Optional">
            {(p) => (
              <textarea
                {...p}
                rows={2}
                maxLength={500}
                className={inputClass}
                value={note}
                onChange={(e) => {
                  setNote(e.target.value);
                  changed();
                }}
              />
            )}
          </Field>
        </section>

        {customer && (
          <AccountingPanel
            status="Will post"
            facts={[
              ["Entry", "number given on save"],
              ["Posting date", formatDate(date || today)],
              ["Journal", method === "mpesa" ? "M-Pesa" : method === "cash" ? "Cash" : "Bank"],
            ]}
            lines={previewLines({
              accounts: accounts.data ?? [],
              method,
              branchId: branchId || customer.home_branch_id,
              customer: customer.name,
              amount: amountText,
              withholding: withholding ? { number: wNumber, amount: certificate } : null,
              matchedTo,
            })}
          />
        )}
      </div>

      <section
        aria-labelledby="allocation-heading"
        className="glass flex min-w-0 flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 id="allocation-heading" className="text-xl font-bold">
            Allocation
            <span className="ml-2 text-sm font-normal text-ink-subtle">
              oldest first, suggested, editable
            </span>
          </h2>
          {typed && (
            <button
              type="button"
              className="btn btn-outline"
              onClick={() => {
                setTyped(null);
                changed();
              }}
            >
              <RotateCcw aria-hidden className="size-4" /> Reset to oldest first
            </button>
          )}
        </div>
        {!customer ? (
          <p className="text-ink-subtle">Choose the customer to see the invoices they owe.</p>
        ) : open.isPending ? (
          <Loading />
        ) : open.error ? (
          <ErrorNotice error={open.error} friendly={PAYMENT_ERROR} />
        ) : invoices.length === 0 ? (
          <p>
            {customer.name} owes nothing now. The whole payment stays on account
            {cents(open.data.on_account) > 0n &&
              `, beside KES ${amount(open.data.on_account)} already there`}
            .
          </p>
        ) : (
          <AllocationTable
            invoices={invoices}
            allocation={allocation}
            errors={check.errors}
            today={today}
            onChange={(lineId, v) => {
              setTyped({ ...allocation, [lineId]: v });
              changed();
            }}
          />
        )}
        {customer && open.data && (
          <dl className="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[auto_1fr]">
            <dt className="text-ink-subtle">Allocated (matched)</dt>
            <dd className="text-right font-semibold tabular-nums">{amount(check.allocated)}</dd>
            <dt className="text-ink-subtle">On account</dt>
            <dd className="text-right font-semibold tabular-nums">{amount(check.onAccount)}</dd>
            <dt className="text-ink-subtle">Balance before → after</dt>
            <dd className="text-right font-semibold tabular-nums">
              {amount(owed)} → {amount(minus(owed, check.allocated))}
            </dd>
          </dl>
        )}
        {customer &&
          open.data &&
          !check.over &&
          cents(check.onAccount) > 0n &&
          cents(total) > 0n && (
            <p
              role="status"
              className="rounded-control bg-info-50 px-4 py-3 text-sm font-semibold text-brand-700"
            >
              KES {amount(check.onAccount)}{" "}
              {invoices.length > 0 && cents(total) > cents(owed)
                ? "more than the open invoices."
                : "is not allocated."}{" "}
              It stays on the customer's account. Finance allocates it to an invoice later.
            </p>
          )}
        {(check.over || errors.allocations) && (
          <p
            role="alert"
            className="rounded-control bg-danger-50 px-4 py-3 text-sm font-semibold text-danger"
          >
            {check.over
              ? `The allocation (KES ${amount(check.allocated)}) is more than the payment (KES ${amount(total)}).`
              : errors.allocations}
          </p>
        )}
        {record.error &&
          !(
            record.error instanceof ApiError &&
            ["VALIDATION_FAILED", "DUPLICATE_REFERENCE"].includes(record.error.code)
          ) && <ErrorNotice error={record.error} friendly={PAYMENT_ERROR} />}
        <div className="mt-auto flex flex-wrap justify-end gap-2">
          <Link to="/finance/payments" className="btn btn-ghost">
            Cancel
          </Link>
          <button type="submit" className="btn btn-primary" disabled={record.isPending}>
            {record.isPending ? <Spinner /> : <Save aria-hidden className="size-5" />} Save payment
          </button>
        </div>
        <p className="text-right text-xs text-ink-subtle">
          Saving posts the receipt and its entry; the allocation becomes matches.
        </p>
      </section>
    </form>
  );
}

function AllocationTable({
  invoices,
  allocation,
  errors,
  today,
  onChange,
}: {
  invoices: OpenInvoice[];
  allocation: Record<string, string>;
  errors: Record<string, string>;
  today: string;
  onChange: (lineId: string, value: string) => void;
}) {
  return (
    <div className="overflow-x-auto rounded-control border border-line bg-white">
      <table className="w-full min-w-[34rem] border-collapse text-sm">
        <caption className="sr-only">Open invoices and what this payment pays on each</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            <th scope="col" className="px-3 py-2">
              Open invoice
            </th>
            <th scope="col" className="px-3 py-2">
              Date
            </th>
            <th scope="col" className="px-3 py-2">
              Due
            </th>
            <th scope="col" className="px-3 py-2 text-right">
              Balance
            </th>
            <th scope="col" className="px-3 py-2 text-right">
              Allocate
            </th>
            <th scope="col" className="px-3 py-2 text-right">
              Left after
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {invoices.map((i) => {
            const v = allocation[i.line_id] ?? "";
            const late = overdueLabel(i.due_date, today);
            const after = isAmount(v) ? minus(i.balance_due, v || "0") : i.balance_due;
            return (
              <tr key={i.line_id} className="align-top">
                <th scope="row" className="px-3 py-2 text-left font-semibold">
                  {i.document}
                  {late && <span className="block text-xs font-semibold text-danger">{late}</span>}
                </th>
                <td className="px-3 py-2 whitespace-nowrap">{formatDate(i.date)}</td>
                <td className="px-3 py-2 whitespace-nowrap">
                  {i.due_date ? formatDate(i.due_date) : "—"}
                </td>
                <td className="px-3 py-2 text-right tabular-nums">{amount(i.balance_due)}</td>
                <td className="px-3 py-2 text-right">
                  <input
                    aria-label={`Allocate to ${i.document}`}
                    aria-invalid={errors[i.line_id] ? true : undefined}
                    inputMode="decimal"
                    className={clsx(inputClass, "w-32 text-right tabular-nums")}
                    value={v}
                    onChange={(e) => onChange(i.line_id, e.target.value)}
                  />
                  {errors[i.line_id] && (
                    <span role="alert" className="mt-1 block text-xs text-danger">
                      {errors[i.line_id]}
                    </span>
                  )}
                </td>
                <td className="px-3 py-2 text-right tabular-nums">{amount(after)}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function Duplicate({
  earlier,
  message,
  reference,
  confirmed,
  error,
  onConfirm,
}: {
  earlier: Payment | undefined;
  message?: string;
  reference: string;
  confirmed: boolean;
  error?: string;
  onConfirm: (v: boolean) => void;
}) {
  return (
    <div
      role="alert"
      className="flex flex-col gap-2 rounded-control border border-warning/40 bg-warning-50 px-4 py-3 text-sm"
    >
      <p className="flex items-start gap-2 font-semibold text-warning">
        <AlertTriangle aria-hidden className="mt-0.5 size-4 shrink-0" />
        {earlier ? (
          <span>
            {reference.trim()} is already recorded on {formatDate(earlier.date)} as {earlier.code} (
            {earlier.customer_name}, KES {amount(earlier.amount)}).
          </span>
        ) : (
          <span>{message}</span>
        )}
      </p>
      {earlier && (
        <Link to="/finance/payments" search={{ payment: earlier.id }} className="font-semibold">
          Open {earlier.code}
        </Link>
      )}
      <CheckboxField
        label="This is a different payment with the same reference"
        checked={confirmed}
        onChange={onConfirm}
      />
      {error && <p className="text-danger">{error}</p>}
    </div>
  );
}

/** The branch's own account the money goes into (plan `finance-revision` 5.4): never another
 * branch's. Cash goes to the branch's cash till, which has no number. */
function ReceivingAccount({ branchId, method }: { branchId: string | null; method: string }) {
  const accounts = useBranchPaymentAccounts(method === "cash" ? null : branchId);
  if (method === "cash" || !branchId || !accounts.data) return null;
  const kind = method === "mpesa" ? "mpesa_till" : "gulf_bank";
  const account = accounts.data.find((a) => a.kind === kind && a.active);
  if (!account)
    return (
      <p
        role="alert"
        className="rounded-control bg-danger-50 px-4 py-3 text-sm font-semibold text-danger"
      >
        This branch's {kind === "mpesa_till" ? "M-Pesa till" : "Gulf account"} is closed. The
        payment will be refused: the branch's head or manager opens it in Settings, Branch payments.
      </p>
    );
  return (
    <p className="text-sm text-ink-subtle" data-testid="receiving-account">
      Into {account.label}: {account.instructions}
      {account.demo && <strong className="ml-2 text-warning">DEMO – cannot receive money</strong>}
    </p>
  );
}
