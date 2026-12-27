//! Ask for a refund (plan `finance-revision` section 8): the customer's unpaid invoices first,
//! with the offer to use the money there; then which payment, how much, why and where to.

import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCustomer } from "../../customers/api";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { FinanceShell } from "../FinanceShell";
import { amount } from "../finance";
import { Area, Problem } from "../dailyClose/parts";
import { useProblems } from "../dailyClose/problems";
import { CONFIRMATION_LABEL } from "../paymentChecker/api";
import { CustomerPicker } from "../receipts/CustomerPicker";
import { cents, plus } from "../receipts/payments";
import {
  accountText,
  REFUND_ERROR,
  REFUND_METHOD,
  refundAccess,
  useAskRefund,
  useRefundOptions,
  type RefundMethod,
  type RefundOptions,
  type RefundSource,
} from "./api";
import { AddRefundAccount } from "./RefundAccounts";

const SHOWN = [
  "source_line_id",
  "amount",
  "method",
  "refund_account_id",
  "reason",
  "method_reason",
  "unpaid_reason",
];

export function NewRefundPage({ customer, line }: { customer?: string; line?: string }) {
  const navigate = useNavigate();
  const access = refundAccess(useCurrentMe());
  const picked = useCustomer(customer ?? "");
  const options = useRefundOptions(access.request ? customer : undefined);
  return (
    <FinanceShell
      tab="refunds"
      refunds
      crumbs={[{ label: "Refunds", to: "/finance/refunds" }, { label: "Ask for a refund" }]}
    >
      <div className="mx-auto flex max-w-3xl flex-col gap-4">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Ask for a refund</h1>
        {!access.request ? (
          <p>Your roles don&apos;t let you ask for refunds.</p>
        ) : (
          <>
            <section className="glass px-5 py-5" aria-label="Customer">
              <CustomerPicker
                value={
                  customer && picked.data
                    ? { ...picked.data, home_branch_id: picked.data.home_branch_id ?? null }
                    : null
                }
                onChange={(c) =>
                  void navigate({ to: "/finance/refunds/new", search: { customer: c?.id } })
                }
              />
            </section>
            {customer &&
              (options.isPending ? (
                <Loading />
              ) : options.error ? (
                <ErrorNotice error={options.error} friendly={REFUND_ERROR} />
              ) : (
                <AskForm key={customer} customer={customer} line={line} options={options.data} />
              ))}
          </>
        )}
      </div>
    </FinanceShell>
  );
}

/** What the customer still owes, and the offer to use the money there instead. */
function Unpaid({
  options,
  source,
  manage,
}: {
  options: RefundOptions;
  source: RefundSource | undefined;
  manage: boolean;
}) {
  const payment = source?.credit.payment_id;
  return (
    <section
      role="alert"
      aria-label="Unpaid invoices"
      className="flex flex-col gap-2 rounded-card bg-warning-50 px-5 py-4 text-sm"
    >
      <h2 className="text-base font-bold">
        This customer still owes KES {amount(plus(...options.unpaid.map((i) => i.balance_due)))}
      </h2>
      <ul>
        {options.unpaid.map((i) => (
          <li key={i.line_id}>
            {i.document}: KES {amount(i.balance_due)}, due {formatDate(i.due_date)}
          </li>
        ))}
      </ul>
      <p>Use the money on these invoices first, unless the customer has a reason not to.</p>
      {manage && payment ? (
        <Link to="/finance/payments" search={{ payment }} className="btn btn-outline self-start">
          Use it on the invoices instead
        </Link>
      ) : (
        <p>Finance can put it on the invoices for you: ask them before you go on.</p>
      )}
    </section>
  );
}

function AskForm({
  customer,
  line,
  options,
}: {
  customer: string;
  line?: string;
  options: RefundOptions;
}) {
  const navigate = useNavigate();
  const manage = refundAccess(useCurrentMe()).manage;
  const ask = useAskRefund();
  const idem = useIdempotencyKey();
  const { fields } = useProblems(ask.error);
  const usable = options.sources.filter((s) => s.may_request && cents(s.refundable) > 0n);
  const [lineId, setLineId] = useState(
    () => (usable.find((s) => s.credit.line_id === line) ?? usable[0])?.credit.line_id ?? "",
  );
  const [value, setValue] = useState("");
  const [chosen, setChosen] = useState<RefundMethod | null>(null);
  const [account, setAccount] = useState("");
  const [reason, setReason] = useState("");
  const [methodReason, setMethodReason] = useState("");
  const [unpaidReason, setUnpaidReason] = useState("");

  const source = usable.find((s) => s.credit.line_id === lineId);
  const method = chosen ?? source?.preferred_method ?? "mpesa";
  const anotherWay = !!source?.preferred_method && source.preferred_method !== method;
  const accounts = options.accounts.filter((a) => a.kind === method && !a.retired_at);
  const accountId = accounts.some((a) => a.id === account) ? account : (accounts[0]?.id ?? "");
  const owes = options.unpaid.length > 0;
  const typed = value.replace(/,/g, "").trim();
  const small =
    method === "cash" &&
    options.cash_limit != null &&
    /^\d+(\.\d{1,2})?$/.test(typed) &&
    cents(typed) <= cents(options.cash_limit);
  const blocked = options.sources.filter((s) => !usable.includes(s));

  const why = (s: RefundSource) =>
    s.credit.confirmation === "waiting"
      ? "not confirmed yet"
      : !s.may_request && cents(s.refundable) > 0n
        ? `received at ${s.credit.branch_name ?? "another branch"}: ask there`
        : cents(s.credit.held) > 0n
          ? "held for an order or another refund"
          : "not money Medina received";

  return (
    <>
      {owes && <Unpaid options={options} source={source} manage={manage} />}
      <section className="glass flex flex-col gap-4 px-5 py-5" aria-label="The refund">
        {usable.length === 0 ? (
          <p>This customer has no money you can refund.</p>
        ) : (
          <form
            className="flex flex-col gap-4"
            noValidate
            aria-label="The refund"
            onSubmit={(e) => {
              e.preventDefault();
              ask.mutate(
                {
                  body: {
                    customer_id: customer,
                    source_line_id: lineId,
                    amount: typed,
                    method,
                    refund_account_id: method === "cash" ? null : accountId || null,
                    reason: reason.trim(),
                    method_reason: anotherWay ? methodReason.trim() || null : null,
                    unpaid_reason: owes ? unpaidReason.trim() || null : null,
                  },
                  idem: idem.key(),
                },
                {
                  onSuccess: (r) =>
                    void navigate({
                      to: "/finance/refunds/$refundId",
                      params: { refundId: r.id },
                    }),
                  onSettled: idem.renew,
                },
              );
            }}
          >
            <SelectField
              label="Payment to refund"
              value={lineId}
              onChange={(v) => {
                setLineId(v);
                setChosen(null);
              }}
              options={usable.map((s) => ({
                value: s.credit.line_id,
                label: `${s.credit.document} · ${formatDate(s.credit.date)} · up to KES ${amount(s.refundable)}`,
              }))}
              hint={source && CONFIRMATION_LABEL[source.credit.confirmation]}
              error={fields.source_line_id}
            />
            <TextField
              label="Amount to refund, KES"
              value={value}
              onChange={setValue}
              inputMode="decimal"
              hint={source && `Up to ${amount(source.refundable)}`}
              error={fields.amount}
            />
            <SelectField
              label="Send it by"
              value={method}
              onChange={(v) => setChosen(v as RefundMethod)}
              options={(["mpesa", "bank", "cash"] as const).map((m) => ({
                value: m,
                label: `${REFUND_METHOD[m]}${m === source?.preferred_method ? " (how they paid)" : ""}`,
              }))}
              error={fields.method}
            />
            {anotherWay && (
              <Area
                label="Why not the way they paid?"
                value={methodReason}
                onChange={setMethodReason}
                error={fields.method_reason}
              />
            )}
            {method === "cash" ? (
              <p className="text-sm">
                {small
                  ? "The head of branch approves this one."
                  : "Finance prepares it and the director approves."}{" "}
                The customer collects the cash at {source?.credit.branch_name}.
              </p>
            ) : accounts.length > 0 ? (
              <SelectField
                label="To"
                value={accountId}
                onChange={setAccount}
                options={accounts.map((a) => ({
                  value: a.id,
                  label: `${accountText(a)}${a.checked_at ? "" : " (not checked yet)"}`,
                }))}
                hint="Only a saved number or account of the customer's"
                error={fields.refund_account_id}
              />
            ) : (
              <div className="flex flex-col gap-2 rounded-card border border-line px-4 py-3">
                <p className="text-sm font-semibold">
                  No {method === "mpesa" ? "M-Pesa number" : "bank account"} is saved for this
                  customer. Save it first; finance checks it with the customer.
                </p>
                <AddRefundAccount
                  customerId={customer}
                  onSaved={(a) => {
                    setChosen(a.kind);
                    setAccount(a.id);
                  }}
                />
              </div>
            )}
            <Area
              label="Why is it refunded?"
              value={reason}
              onChange={setReason}
              error={fields.reason}
            />
            {owes && (
              <Area
                label="Why not use it on the unpaid invoices?"
                value={unpaidReason}
                onChange={setUnpaidReason}
                error={fields.unpaid_reason}
              />
            )}
            <Problem error={ask.error} shown={SHOWN} friendly={REFUND_ERROR} />
            <button
              type="submit"
              className="btn btn-primary self-start"
              disabled={
                ask.isPending || !typed || !reason.trim() || (method !== "cash" && !accountId)
              }
            >
              Ask for the refund
            </button>
          </form>
        )}
        {blocked.length > 0 && (
          <div className="text-sm text-ink-subtle">
            <h2 className="font-semibold">Can&apos;t be refunded now</h2>
            <ul>
              {blocked.map((s) => (
                <li key={s.credit.line_id}>
                  {s.credit.document}, KES {amount(s.credit.open)}: {why(s)}
                </li>
              ))}
            </ul>
          </div>
        )}
      </section>
    </>
  );
}
