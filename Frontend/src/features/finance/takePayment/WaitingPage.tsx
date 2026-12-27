//! Payments waiting for their order (plan `finance-revision` F4): M-Pesa money that arrived
//! with no order yet, oldest first, refreshed every 10 seconds. Each shows how long it has
//! waited (new, reminded, or the head of branch told) and the branch's open cash orders it
//! may pay, exact matches first: one exact match confirms with one click; several of the same
//! amount need the last 4 characters of the customer's code.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { orderReference as orderRef } from "../../warehouse/warehouse";
import { FinanceShell } from "../FinanceShell";
import { amount } from "../finance";
import {
  PAY_ERROR,
  useConfirmWaiting,
  useWaitingPayments,
  type ConfirmWaiting,
  type WaitingPayment,
} from "./api";

const ALERT: Record<string, { label: string; tone: string }> = {
  new: { label: "New", tone: "bg-info-50" },
  repeat: { label: "Still waiting", tone: "bg-warning-50" },
  escalated: { label: "Head of branch told", tone: "bg-danger-50 text-danger" },
};

interface Done {
  w: WaitingPayment;
  result: ConfirmWaiting;
}

function Waiting({ w, onDone }: { w: WaitingPayment; onDone: (d: Done) => void }) {
  const confirm = useConfirmWaiting();
  const idem = useIdempotencyKey();
  const [codeEnd, setCodeEnd] = useState("");
  const alert = ALERT[w.alert] ?? ALERT.new!;
  const needsCode = w.needs_customer_code || confirm.error?.code === "CUSTOMER_CODE_NEEDED";
  const go = (orderId: string) =>
    confirm.mutate(
      {
        receiptId: w.receipt_id,
        orderId,
        codeEnd: needsCode ? codeEnd : undefined,
        idem: idem.key(),
      },
      { onSuccess: (result) => onDone({ w, result }), onSettled: () => idem.renew() },
    );
  return (
    <li
      data-testid="waiting-payment"
      className={clsx(
        "glass flex flex-col gap-3 px-5 py-4",
        w.alert === "escalated" && "border-2 border-danger",
      )}
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-lg font-bold">KES {amount(w.amount)}</span>
        <span className={clsx("rounded-full px-2 py-0.5 text-xs font-semibold", alert.tone)}>
          {alert.label}
        </span>
        <span className="text-sm text-ink-subtle">
          {w.payer_name ?? "Unknown payer"} · {w.branch_name} · {formatDateTime(w.received_at)} ·
          waiting {w.minutes_waiting} min
        </span>
      </div>
      {needsCode && (
        <label className="flex max-w-xs flex-col gap-1 text-sm font-semibold">
          Last 4 characters of the customer&apos;s code
          <input
            className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
            maxLength={4}
            value={codeEnd}
            onChange={(e) => setCodeEnd(e.target.value)}
          />
        </label>
      )}
      {w.candidates.length === 0 ? (
        <p className="text-sm">No open cash order at this branch fits this payment yet.</p>
      ) : (
        <ul className="flex flex-col gap-2" aria-label="Orders it may pay">
          {w.candidates.map((c) => (
            <li key={c.order_id} className="flex flex-wrap items-center gap-3 text-sm">
              <Link
                to="/sales/orders/$orderId"
                params={{ orderId: c.order_id }}
                className="font-semibold text-brand-700 hover:underline"
              >
                {orderRef(c.order_number)}
              </Link>
              <span>
                {c.customer_name} · KES {amount(c.due)} due
                {c.exact && " · exact amount"}
              </span>
              <button
                type="button"
                className={clsx("btn", w.one_click === c.order_id ? "btn-primary" : "btn-outline")}
                disabled={confirm.isPending || (needsCode && codeEnd.trim().length !== 4)}
                onClick={() => go(c.order_id)}
                aria-label={`Confirm for ${orderRef(c.order_number)}`}
              >
                Confirm
              </button>
            </li>
          ))}
        </ul>
      )}
      {confirm.error && <ErrorNotice error={confirm.error} friendly={PAY_ERROR} />}
    </li>
  );
}

export function WaitingPage() {
  const waiting = useWaitingPayments();
  const [done, setDone] = useState<Done[]>([]);
  return (
    <FinanceShell tab="waiting" waiting crumbs={[{ label: "Payments waiting" }]}>
      <div className="mx-auto flex max-w-4xl flex-col gap-4">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Payments waiting</h1>
          <p className="mt-1">
            M-Pesa money that arrived without an order. Match each one to the order it pays. This
            list refreshes by itself.
          </p>
        </header>
        {done.length > 0 && (
          <ul role="status" className="flex flex-col gap-1 rounded-card bg-success-50 px-4 py-3">
            {done.map(({ w, result }) => (
              <li key={w.receipt_id}>
                <span className="font-semibold">
                  KES {amount(w.amount)} for {orderRef(result.taking.order_number)}:{" "}
                  {result.message}
                </span>{" "}
                <span className="text-sm text-ink-subtle">receipt {result.taking.reference}</span>
              </li>
            ))}
          </ul>
        )}
        {waiting.isPending ? (
          <Loading />
        ) : waiting.error ? (
          <ErrorNotice error={waiting.error} friendly={PAY_ERROR} />
        ) : waiting.data.length === 0 ? (
          <p className="glass px-5 py-4">Nothing is waiting. Well done.</p>
        ) : (
          <ul className="flex flex-col gap-3">
            {waiting.data.map((w) => (
              <Waiting key={w.receipt_id} w={w} onDone={(d) => setDone((all) => [d, ...all])} />
            ))}
          </ul>
        )}
      </div>
    </FinanceShell>
  );
}
