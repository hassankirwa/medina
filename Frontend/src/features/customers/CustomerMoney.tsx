//! A customer's money on account (plan `finance-revision` 4.1, 4.5, 5A.4; F2), on the Credit
//! tab for everyone who reads customers:
//! - Available (confirmed, not held), held for orders (F3) and waiting for confirmation, with
//!   each credit and how it was confirmed, and which orders hold what.
//! - The seller's check: the code the customer reads out, or their whole message pasted, at
//!   the seller's branch. The branch's payments waiting for a customer show amount, time and
//!   account, never the code. A customer's message alone never confirms.
//! - Mark checked (4.5), when the phone is down: someone other than who recorded the payment
//!   saw it in Medina's own account.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, SelectField, TextField, inputClass } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { amount } from "../finance/finance";
import { formatDateTime } from "../products/labels";
import { Loading } from "../products/ProductsShell";
import {
  ACCOUNT_KIND_LABEL,
  CONFIRMATION_LABEL,
  confirmBranches,
  mayHandCheck,
  useCheckCode,
  useCustomerMoney,
  useHandCheck,
  useWaitingReceipts,
  type CodeCheck,
  type CustomerCredit,
} from "../finance/paymentChecker/api";
import { HoldRow } from "../finance/balanceHolds/BalancePanel";
import { useHolds, type BalanceHold } from "../finance/balanceHolds/api";
import type { Customer } from "./api";

const newKey = () => crypto.randomUUID();

const RESULT_TONE: Record<CodeCheck["result"], string> = {
  confirmed: "bg-success-50 text-success",
  not_seen: "bg-warning-50",
  code_used: "bg-danger-50 text-danger",
  unreadable: "bg-warning-50",
};

const RESULT_TITLE: Record<CodeCheck["result"], string> = {
  confirmed: "Confirmed",
  not_seen: "Not seen yet",
  code_used: "Code already used",
  unreadable: "Not a code",
};

function CodeCheckForm({ customer }: { customer: Customer }) {
  const me = useCurrentMe();
  const branches = confirmBranches(me);
  const [branchId, setBranchId] = useState(branches[0]?.id ?? "");
  const [code, setCode] = useState("");
  const [expected, setExpected] = useState("");
  const [idem, setIdem] = useState(newKey);
  const check = useCheckCode();
  const waiting = useWaitingReceipts(branchId || null);
  if (branches.length === 0) return null;
  const result = check.data;
  const submit = () =>
    check.mutate(
      {
        body: {
          branch_id: branchId,
          customer_id: customer.id,
          code,
          expected_amount: expected.trim() || null,
        },
        idem,
      },
      {
        onSettled: () => setIdem(newKey()),
        onSuccess: (r) => {
          if (r.result === "confirmed") {
            setCode("");
            setExpected("");
          }
        },
      },
    );
  return (
    <section aria-labelledby="check-code" className="glass flex flex-col gap-3 px-5 py-4 sm:px-7">
      <h3 id="check-code" className="text-base font-bold">
        Confirm a payment by its code
      </h3>
      <p className="text-sm text-ink-subtle">
        Ask the customer for the M-Pesa code, or paste their whole message. Never release goods on
        the customer&apos;s message alone.
      </p>
      <div className="grid gap-3 sm:grid-cols-[1fr_2fr_1fr]">
        {branches.length > 1 ? (
          <SelectField
            label="At"
            value={branchId}
            onChange={setBranchId}
            options={branches.map((b) => ({ value: b.id, label: b.name }))}
          />
        ) : (
          <p className="text-sm">
            <span className="block font-semibold">At</span>
            {branches[0]?.name}
          </p>
        )}
        <Field label="Code or message">
          {(p) => (
            <textarea
              {...p}
              className={clsx(inputClass, "min-h-10 py-2 font-mono")}
              value={code}
              maxLength={1000}
              onChange={(e) => setCode(e.target.value)}
            />
          )}
        </Field>
        <TextField
          label="Amount the customer says"
          inputMode="decimal"
          value={expected}
          onChange={setExpected}
        />
      </div>
      <div>
        <button
          type="button"
          className="btn btn-primary"
          disabled={!code.trim() || !branchId || check.isPending}
          onClick={submit}
        >
          Check the code
        </button>
      </div>
      {check.error && <ErrorNotice error={check.error} />}
      {result && (
        <div
          role="status"
          data-testid="code-result"
          className={clsx("rounded-card px-4 py-3 text-sm", RESULT_TONE[result.result])}
        >
          <p className="font-bold">{RESULT_TITLE[result.result]}</p>
          <p>{result.message}</p>
          {result.result !== "confirmed" && result.tries_left <= 2 && (
            <p className="mt-1 font-semibold">
              {result.tries_left} wrong {result.tries_left === 1 ? "code" : "codes"} left today.
            </p>
          )}
        </div>
      )}
      <div>
        <h4 className="text-sm font-semibold">Payments waiting for a customer here</h4>
        {waiting.data?.length === 0 && <p className="text-sm text-ink-subtle">None right now.</p>}
        <ul className="mt-1 flex flex-col gap-1 text-sm" data-testid="waiting-receipts">
          {waiting.data?.map((r) => (
            <li key={r.id}>
              KES {amount(r.amount)} · {ACCOUNT_KIND_LABEL[r.account_kind]} ·{" "}
              {formatDateTime(r.received_at)}
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}

function HandCheckButton({ credit }: { credit: CustomerCredit }) {
  const check = useHandCheck();
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const [idem] = useState(newKey);
  if (!open) {
    return (
      <button type="button" className="btn btn-secondary" onClick={() => setOpen(true)}>
        Mark checked
      </button>
    );
  }
  return (
    <div className="flex flex-col gap-2">
      <TextField
        label="Where you saw it in Medina's own account"
        value={note}
        onChange={setNote}
        required
      />
      <button
        type="button"
        className="btn btn-primary"
        disabled={!note.trim() || check.isPending}
        onClick={() =>
          check.mutate(
            { paymentId: credit.payment_id ?? "", note, idem },
            {
              onSuccess: () => setOpen(false),
            },
          )
        }
      >
        Checked
      </button>
      {check.error && <ErrorNotice error={check.error} />}
    </div>
  );
}

/** Which orders hold what (F3): live holds first, then the last finished ones. */
function CustomerHolds({ customerId }: { customerId: string }) {
  const holds = useHolds({ customer_id: customerId });
  if (holds.isPending || holds.error || holds.data.length === 0) return null;
  const rank = (h: BalanceHold) =>
    h.status === "awaiting_approval" || h.status === "held" ? 0 : 1;
  const shown = [...holds.data].sort((a, b) => rank(a) - rank(b)).slice(0, 10);
  return (
    <section
      aria-labelledby="customer-holds"
      className="glass flex flex-col gap-2 px-5 py-4 sm:px-7"
    >
      <h3 id="customer-holds" className="text-base font-bold">
        Balance used on orders
      </h3>
      <ul className="flex flex-col gap-2">
        {shown.map((h) => (
          <li key={h.id}>
            <Link
              to="/sales/orders/$orderId"
              params={{ orderId: h.order_id }}
              className="text-sm font-semibold underline"
            >
              {h.order_code}
            </Link>
            <ul>
              <HoldRow hold={h} />
            </ul>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function CustomerMoneyPanel({ customer }: { customer: Customer }) {
  const me = useCurrentMe();
  const money = useCustomerMoney(customer.id);
  return (
    <div className="flex flex-col gap-4">
      <section
        aria-labelledby="money-on-account"
        className="glass flex flex-col gap-3 px-5 py-4 sm:px-7"
      >
        <h3 id="money-on-account" className="text-base font-bold">
          Money on account
        </h3>
        {money.isPending ? (
          <Loading />
        ) : money.error ? (
          <ErrorNotice error={money.error} />
        ) : (
          <>
            <dl className="grid grid-cols-3 gap-4" data-testid="customer-money">
              <div>
                <dt className="text-sm text-ink-subtle">Available</dt>
                <dd className="text-lg font-bold text-success">
                  KES {amount(money.data.available)}
                </dd>
              </div>
              <div>
                <dt className="text-sm text-ink-subtle">Held for orders</dt>
                <dd className="text-lg font-bold">KES {amount(money.data.held)}</dd>
              </div>
              <div>
                <dt className="text-sm text-ink-subtle">Waiting for confirmation</dt>
                <dd className="text-lg font-bold text-warning">KES {amount(money.data.waiting)}</dd>
              </div>
            </dl>
            {money.data.credits.length > 0 && (
              <ul
                className="flex flex-col divide-y divide-line text-sm"
                data-testid="customer-credits"
              >
                {money.data.credits.map((c) => (
                  <li
                    key={c.line_id}
                    className="flex flex-wrap items-center justify-between gap-3 py-2"
                  >
                    <span>
                      <span className="font-semibold">{c.document}</span> · {c.date}
                      {c.branch_name && ` · ${c.branch_name}`} · KES {amount(c.open)}
                      {c.held !== "0.00" && ` (KES ${amount(c.held)} held)`}
                      <span
                        className={clsx(
                          "block text-xs",
                          c.confirmation === "waiting" ? "text-warning" : "text-ink-subtle",
                        )}
                      >
                        {CONFIRMATION_LABEL[c.confirmation]}
                        {c.checked_by_name && ` by ${c.checked_by_name}`}
                      </span>
                    </span>
                    {c.confirmation === "waiting" &&
                      c.payment_id &&
                      (c.method === "mpesa" || c.method === "bank_transfer") &&
                      c.recorded_by_id !== me.user_id &&
                      mayHandCheck(me, c.branch_id) && <HandCheckButton credit={c} />}
                  </li>
                ))}
              </ul>
            )}
          </>
        )}
      </section>
      <CustomerHolds customerId={customer.id} />
      <CodeCheckForm customer={customer} />
    </div>
  );
}
