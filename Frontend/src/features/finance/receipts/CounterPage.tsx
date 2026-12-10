//! Finance → Counter receipt (designs F5c, F5c phone; plan `finance` phase 5.3): a branch
//! counter takes a payment from a customer, dated today, at its own branch. It goes to the
//! oldest invoice first; the screen says which and what the balance becomes, never the
//! accounting. Saving gives the receipt number, then the 80 mm receipt prints or goes on
//! WhatsApp. Today's receipts at this counter sit below, with the cash to hand over. Laid out
//! for a phone first: one column, large targets.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { CheckCircle2, MessageCircle, Printer, Save } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../../api/client";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { CheckboxField, SelectField, TextField } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { localToday } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { CustomerPicker, type PickedCustomer } from "./CustomerPicker";
import { ReceiptsNav } from "./parts";
import {
  COUNTER_METHODS,
  METHOD_LABEL,
  PAYMENT_ERROR,
  REFERENCE_LABEL,
  cents,
  counterBranch,
  isAmount,
  minus,
  normalizeAmount,
  oldestFirst,
  paymentAccess,
  plus,
} from "./payments";
import {
  useCustomerOpen,
  usePayments,
  useRecordPayment,
  type Payment,
  type PaymentMethod,
} from "./paymentsApi";
import { whatsAppLink } from "./receipt";

export function CounterPage() {
  const me = useCurrentMe();
  const access = paymentAccess(me);
  const [chosen, setChosen] = useState("");
  const branchId = counterBranch(me, access) ?? (chosen || null);
  const branchName = me.branches.find((b) => b.branch.id === branchId)?.branch.name;
  const counters = me.branches.filter((b) => access.counterBranches.includes(b.branch.id));
  return (
    <FinanceShell tab="payments" counter crumbs={[{ label: "Counter receipt" }]}>
      <div className="mx-auto flex max-w-5xl flex-col gap-5">
        <ReceiptsNav current="counter" />
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Take payment{branchName ? ` · ${branchName}` : ""}
          </h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            Money paid at this counter today. It goes to the customer's oldest invoice; the customer
            gets a receipt.
          </p>
        </header>
        {access.counterBranches.length === 0 ? (
          <p className="glass px-5 py-5 sm:px-7">
            Payments are taken at a branch counter. Your roles don't include a counter; finance
            records payments under Record payment.
          </p>
        ) : !branchId ? (
          <section className="glass px-5 py-5 sm:px-7">
            <SelectField
              label="Counter"
              value={chosen}
              placeholder="Choose the branch you're at"
              options={counters.map((b) => ({ value: b.branch.id, label: b.branch.name }))}
              onChange={setChosen}
            />
          </section>
        ) : (
          <div className="grid gap-5 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
            <CounterForm key={branchId} branchId={branchId} />
            <Today branchId={branchId} />
          </div>
        )}
      </div>
    </FinanceShell>
  );
}

function CounterForm({ branchId }: { branchId: string }) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const record = useRecordPayment();
  const intent = useIdempotencyKey();
  const [customer, setCustomer] = useState<PickedCustomer | null>(null);
  const [method, setMethod] = useState<PaymentMethod>("cash");
  const [money, setMoney] = useState("");
  const [reference, setReference] = useState("");
  const [chequeBank, setChequeBank] = useState("");
  const [paidBy, setPaidBy] = useState("");
  const [confirmDuplicate, setConfirmDuplicate] = useState(false);
  const [missing, setMissing] = useState<Record<string, string>>({});
  const [saved, setSaved] = useState<Payment | null>(null);
  const open = useCustomerOpen(customer?.id ?? null);

  const amountText = normalizeAmount(money) ?? "0.00";
  const invoices = open.data?.invoices ?? [];
  const split = oldestFirst(amountText, invoices);
  const touched = invoices.filter((i) => cents(split[i.line_id] ?? "0") > 0n);
  const owed = open.data?.owed ?? "0.00";
  const allocated = plus(...touched.map((i) => split[i.line_id]!));
  const errors = {
    ...(record.error instanceof ApiError && record.error.code === "VALIDATION_FAILED"
      ? fieldErrors(record.error.fields)
      : {}),
    ...missing,
  };
  const duplicate = record.error instanceof ApiError && record.error.code === "DUPLICATE_REFERENCE";

  const changed = () => {
    intent.renew();
    setMissing({});
    if (record.error) record.reset();
  };

  const save = (then: "print" | "whatsapp") => (e?: FormEvent) => {
    e?.preventDefault();
    const m: Record<string, string> = {};
    if (!customer) m.customer_id = "Choose the customer.";
    if (!isAmount(money) || cents(amountText) <= 0n) m.amount = "Type the amount received.";
    if (method !== "cash" && !reference.trim())
      m.reference = `Type the ${REFERENCE_LABEL[method]?.toLowerCase()}.`;
    if (method === "cheque" && !chequeBank.trim()) m.cheque_bank = "Say which bank.";
    setMissing(m);
    if (Object.keys(m).length > 0 || !customer) return;
    record.mutate(
      {
        key: intent.key(),
        body: {
          customer_id: customer.id,
          branch_id: branchId,
          method,
          amount: amountText,
          reference: method === "cash" ? null : reference.trim(),
          cheque_bank: method === "cheque" ? chequeBank.trim() : null,
          paid_by: paidBy.trim() || null,
          at_counter: true,
          confirm_duplicate: confirmDuplicate,
        },
      },
      {
        onSuccess: (p) => {
          intent.renew();
          if (then === "print")
            void navigate({
              to: "/finance/payments/$paymentId/receipt",
              params: { paymentId: p.id },
            });
          else setSaved(p);
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) intent.renew();
        },
      },
    );
  };

  if (saved)
    return (
      <section
        aria-labelledby="saved-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="saved-heading" className="flex items-center gap-2 text-xl font-bold text-success">
          <CheckCircle2 aria-hidden className="size-6" /> Saved as {saved.code}
        </h2>
        <p>
          KES {amount(saved.amount)} from {saved.customer_name},{" "}
          {METHOD_LABEL[saved.method].toLowerCase()}.
        </p>
        <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
          <a
            href={whatsAppLink(saved, me.organization.name)}
            target="_blank"
            rel="noreferrer"
            className="btn btn-primary"
          >
            <MessageCircle aria-hidden className="size-5" /> Send on WhatsApp
          </a>
          <Link
            to="/finance/payments/$paymentId/receipt"
            params={{ paymentId: saved.id }}
            className="btn btn-outline"
          >
            <Printer aria-hidden className="size-5" /> Print receipt
          </Link>
          <button type="button" className="btn btn-ghost" onClick={() => setSaved(null)}>
            Take another payment
          </button>
        </div>
      </section>
    );

  return (
    <form
      onSubmit={save("print")}
      noValidate
      aria-labelledby="counter-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="counter-heading" className="text-xl font-bold">
        Counter payment
      </h2>
      <CustomerPicker
        value={customer}
        error={errors.customer_id}
        onChange={(c) => {
          setCustomer(c);
          changed();
        }}
      />
      <fieldset>
        <legend className="mb-1.5 text-sm font-semibold text-ink">Method</legend>
        <div className="grid grid-cols-2 gap-2 sm:flex sm:flex-wrap">
          {COUNTER_METHODS.map((m) => (
            <label
              key={m}
              className={clsx(
                "inline-flex min-h-12 cursor-pointer items-center justify-center rounded-control border px-4 text-sm font-semibold",
                method === m
                  ? "border-brand-600 bg-brand-50 text-brand-700"
                  : "border-line bg-white text-ink",
              )}
            >
              <input
                type="radio"
                name="counter-method"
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
          label="Amount received (KES)"
          inputMode="decimal"
          value={money}
          placeholder="0.00"
          error={errors.amount}
          onChange={(v) => {
            setMoney(v);
            changed();
          }}
        />
        <TextField
          label="Paid by"
          hint="Optional: who brought the money"
          value={paidBy}
          onChange={(v) => {
            setPaidBy(v);
            changed();
          }}
        />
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
        {method === "cheque" && (
          <TextField
            label="Bank"
            value={chequeBank}
            error={errors.cheque_bank}
            onChange={(v) => {
              setChequeBank(v);
              changed();
            }}
          />
        )}
      </div>

      {customer &&
        (open.isPending ? (
          <Loading />
        ) : open.error ? (
          <ErrorNotice error={open.error} friendly={PAYMENT_ERROR} />
        ) : (
          <p role="status" className="rounded-control bg-info-50 px-4 py-3 text-sm">
            {cents(amountText) === 0n ? (
              <>
                {customer.name} owes KES {amount(owed)}
                {invoices[0] ? `; the oldest invoice is ${invoices[0].document}.` : "."}
              </>
            ) : touched.length === 0 ? (
              <>Nothing is owed: the payment stays on account.</>
            ) : (
              <>
                Goes to {touched.length === 1 ? "the oldest invoice" : "the oldest invoices"}:{" "}
                {touched
                  .map(
                    (i) =>
                      `${i.document} (${amount(i.balance_due)} → ${amount(minus(i.balance_due, split[i.line_id]!))})`,
                  )
                  .join(", ")}
                . Balance {amount(owed)} → {amount(minus(owed, allocated))}.
                {cents(amountText) > cents(allocated) &&
                  ` KES ${amount(minus(amountText, allocated))} stays on account.`}
              </>
            )}
          </p>
        ))}

      {duplicate && (
        <div
          role="alert"
          className="flex flex-col gap-2 rounded-control bg-warning-50 px-4 py-3 text-sm"
        >
          <p className="font-semibold text-warning">{record.error?.message}</p>
          <CheckboxField
            label="This is a different payment with the same reference"
            checked={confirmDuplicate}
            onChange={(v) => {
              setConfirmDuplicate(v);
              intent.renew();
            }}
          />
        </div>
      )}
      {record.error &&
        !(
          record.error instanceof ApiError &&
          ["VALIDATION_FAILED", "DUPLICATE_REFERENCE"].includes(record.error.code)
        ) && <ErrorNotice error={record.error} friendly={PAYMENT_ERROR} />}

      <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:justify-end">
        <button type="submit" className="btn btn-primary min-h-12" disabled={record.isPending}>
          {record.isPending ? <Spinner /> : <Printer aria-hidden className="size-5" />} Save &amp;
          print receipt
        </button>
        <button
          type="button"
          className="btn btn-outline min-h-12"
          disabled={record.isPending}
          onClick={() => save("whatsapp")()}
        >
          <Save aria-hidden className="size-5" /> Save &amp; send on WhatsApp
        </button>
      </div>
    </form>
  );
}

function Today({ branchId }: { branchId: string }) {
  const today = localToday();
  const list = usePayments({ branch_id: branchId, from: today, to: today, limit: 200 });
  const items = (list.data?.items ?? []).filter((p) => p.at_counter);
  const cash = plus(
    ...items.filter((p) => p.method === "cash" && p.status !== "reversed").map((p) => p.amount),
  );
  return (
    <section
      aria-labelledby="today-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="today-heading" className="text-xl font-bold">
        Today at this counter
      </h2>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} friendly={PAYMENT_ERROR} />
      ) : items.length === 0 ? (
        <p className="text-sm text-ink-subtle">No payments taken here today.</p>
      ) : (
        <ul className="divide-y divide-line rounded-control border border-line bg-white">
          {items.map((p) => (
            <li key={p.id} className="flex items-start justify-between gap-3 px-3 py-2 text-sm">
              <span className="min-w-0">
                <Link
                  to="/finance/payments/$paymentId/receipt"
                  params={{ paymentId: p.id }}
                  className="font-semibold tabular-nums"
                >
                  {p.code}
                </Link>
                <span className="block text-ink-subtle">
                  {p.customer_name} · {METHOD_LABEL[p.method]}
                </span>
              </span>
              <span className="tabular-nums">{amount(p.amount)}</span>
            </li>
          ))}
        </ul>
      )}
      <p className="text-sm font-semibold">
        Cash total {amount(cash)}
        <span className="block font-normal text-ink-subtle">
          Hand it over at the end of the day.
        </span>
      </p>
    </section>
  );
}
