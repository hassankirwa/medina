//! A customer's balance on an order (plan `finance-revision` F3, 4.2 to 4.4):
//! - What the order still has to pay, and the customer's confirmed money free to use, with
//!   where each part was received.
//! - Overdue invoices first (4.2.9): using the money on a new order needs a reason and a head
//!   of branch.
//! - "Use balance": the amount and who at the customer agreed. Money from another branch waits
//!   for a Balance approver here; the invoice takes the held money when it is issued.
//! - The order's holds, to confirm or give back with a reason.

import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { ReasonDialog } from "../../sales/parts";
import { amount } from "../finance";
import {
  HOLD_ERROR,
  HOLD_STATUS_LABEL,
  holdAccess,
  mayConfirm,
  useConfirmHold,
  useOrderBalance,
  useReleaseHold,
  useUseBalance,
  type BalanceHold,
  type OrderBalance,
} from "./api";

const STATUS_TONE: Record<BalanceHold["status"], string> = {
  awaiting_approval: "bg-warning-50",
  held: "bg-info-50",
  applied: "bg-success-50 text-success",
  released: "bg-surface-muted",
};

/** One hold: its amount, where the money came from, its status and what may be done. */
export function HoldRow({ hold }: { hold: BalanceHold }) {
  const me = useCurrentMe();
  const confirm = useConfirmHold();
  const release = useReleaseHold();
  const confirmKey = useIdempotencyKey();
  const releaseKey = useIdempotencyKey();
  const [releasing, setReleasing] = useState(false);
  const live = hold.status === "awaiting_approval" || hold.status === "held";
  const mayRelease = live && holdAccess(me, hold.selling_branch_id).release;
  return (
    <li data-testid="balance-hold" className="flex flex-col gap-1 border-t border-line pt-2">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-semibold">KES {amount(hold.amount)}</span>
        <span className={clsx("rounded-full px-2 py-0.5 text-xs", STATUS_TONE[hold.status])}>
          {HOLD_STATUS_LABEL[hold.status]}
        </span>
        {hold.cross_branch && (
          <span className="text-xs text-ink-subtle">
            received at {hold.receiving_branch_name ?? "another branch"}
          </span>
        )}
      </div>
      <p className="text-sm text-ink-subtle">
        From {hold.source_document} ({hold.source_date}) · agreed by {hold.agreed_by} · asked by{" "}
        {hold.requested_by_name}, {formatDateTime(hold.requested_at)}
      </p>
      {hold.overdue && hold.request_reason && (
        <p className="text-sm">Overdue invoices: {hold.request_reason}</p>
      )}
      {hold.approved_by_name && (
        <p className="text-sm text-ink-subtle">
          Confirmed by {hold.approved_by_name}
          {hold.self_approved ? " (their own request)" : ""}
        </p>
      )}
      {hold.uses.map((u) => (
        <p key={u.invoice_id} className="text-sm">
          KES {amount(u.amount)} on {u.invoice_code}
        </p>
      ))}
      {hold.status === "held" && hold.applied !== "0.00" && (
        <p className="text-sm">KES {amount(hold.remaining)} still held for the next invoice</p>
      )}
      {hold.release_reason && (
        <p className="text-sm text-ink-subtle">
          KES {amount(hold.released)} given back: {hold.release_reason}
        </p>
      )}
      {(mayConfirm(me, hold) || mayRelease) && (
        <div className="flex flex-wrap gap-2">
          {mayConfirm(me, hold) && (
            <button
              type="button"
              className="btn btn-primary"
              disabled={confirm.isPending}
              onClick={() =>
                confirm.mutate(
                  { hold, idem: confirmKey.key() },
                  { onSettled: () => confirmKey.renew() },
                )
              }
            >
              {hold.requested_by_id === me.user_id ? "Confirm my request" : "Confirm"}
            </button>
          )}
          {mayRelease && (
            <button
              type="button"
              className="btn btn-danger-outline"
              onClick={() => setReleasing(true)}
            >
              {hold.status === "awaiting_approval" ? "Refuse" : "Give back"}
            </button>
          )}
        </div>
      )}
      {confirm.error && <ErrorNotice error={confirm.error} friendly={HOLD_ERROR} />}
      {releasing && (
        <ReasonDialog
          title={hold.status === "awaiting_approval" ? "Refuse this use" : "Give the money back"}
          description={`KES ${amount(hold.remaining)} goes back to the customer's available balance.`}
          action={hold.status === "awaiting_approval" ? "Refuse" : "Give back"}
          pending={release.isPending}
          error={release.error}
          onSubmit={(reason) =>
            release.mutate(
              { hold, reason, idem: releaseKey.key() },
              {
                onSuccess: () => setReleasing(false),
                onSettled: () => releaseKey.renew(),
              },
            )
          }
          onClose={() => setReleasing(false)}
        />
      )}
    </li>
  );
}

function UseBalanceForm({ balance }: { balance: OrderBalance }) {
  const use = useUseBalance(balance.order_id);
  const idem = useIdempotencyKey();
  const [amountText, setAmount] = useState("");
  const [agreedBy, setAgreedBy] = useState("");
  const [reason, setReason] = useState("");
  const overdue = balance.overdue.length > 0;
  const field = (name: string) => use.error?.fields.find((f) => f.field === name)?.message;
  const submit = () =>
    use.mutate(
      {
        body: {
          amount: amountText.trim(),
          agreed_by: agreedBy.trim(),
          reason: overdue ? reason.trim() || null : null,
        },
        idem: idem.key(),
      },
      {
        onSuccess: () => {
          setAmount("");
          setReason("");
        },
        onSettled: () => idem.renew(),
      },
    );
  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <TextField
        label="Amount to use (KES)"
        inputMode="decimal"
        value={amountText}
        onChange={setAmount}
        error={field("amount")}
      />
      <TextField
        label="Who at the customer agreed"
        value={agreedBy}
        onChange={setAgreedBy}
        error={field("agreed_by")}
      />
      {overdue && (
        <TextField
          label="Why use it here instead of the overdue invoices"
          value={reason}
          onChange={setReason}
          error={field("reason")}
        />
      )}
      <div className="flex flex-wrap gap-2">
        <button
          type="submit"
          className="btn btn-primary"
          disabled={!amountText.trim() || !agreedBy.trim() || use.isPending}
        >
          {use.isPending ? "Using…" : "Use balance"}
        </button>
        <button
          type="button"
          className="btn btn-ghost"
          onClick={() =>
            setAmount(
              [balance.still_to_pay, balance.money.available].sort(
                (a, b) => Number(a) - Number(b),
              )[0] ?? "",
            )
          }
        >
          Use as much as possible
        </button>
      </div>
      {use.error && !use.error.fields.length && (
        <ErrorNotice error={use.error} friendly={HOLD_ERROR} />
      )}
    </form>
  );
}

/** The order page's "Customer balance" card: nothing for a draft or cancelled order. */
export function OrderBalancePanel({
  orderId,
  siteId,
  status,
}: {
  orderId: string;
  siteId: string;
  status: string;
}) {
  const me = useCurrentMe();
  const shown = status !== "draft" && status !== "cancelled";
  const balance = useOrderBalance(orderId, shown);
  if (!shown || balance.isPending) return null;
  if (balance.error) {
    // No right to see it here: say nothing.
    return balance.error.status === 403 ? null : (
      <section className="glass px-5 py-4">
        <ErrorNotice error={balance.error} />
      </section>
    );
  }
  const b = balance.data;
  const access = holdAccess(me, siteId);
  const free = b.money.credits.filter(
    (c) => c.confirmation !== "waiting" && Number(c.open) > Number(c.held),
  );
  const mayUse =
    access.use && !b.hold_over && Number(b.money.available) > 0 && Number(b.still_to_pay) > 0;
  return (
    <section
      aria-labelledby="balance-heading"
      data-testid="order-balance"
      className="glass flex flex-col gap-3 px-5 py-5"
    >
      <h2 id="balance-heading" className="text-xl font-bold">
        Customer balance
      </h2>
      <dl className="grid grid-cols-2 gap-2 text-sm">
        <div>
          <dt className="text-ink-subtle">Available to use</dt>
          <dd className="text-lg font-bold" data-testid="balance-available">
            KES {amount(b.money.available)}
          </dd>
        </div>
        <div>
          <dt className="text-ink-subtle">Still to pay</dt>
          <dd className="text-lg font-bold" data-testid="still-to-pay">
            KES {amount(b.still_to_pay)}
          </dd>
        </div>
        {b.held !== "0.00" && (
          <div>
            <dt className="text-ink-subtle">Held for this order</dt>
            <dd className="font-semibold">KES {amount(b.held)}</dd>
          </div>
        )}
        {b.money.waiting !== "0.00" && (
          <div>
            <dt className="text-ink-subtle">Waiting for confirmation</dt>
            <dd className="font-semibold">KES {amount(b.money.waiting)}</dd>
          </div>
        )}
      </dl>
      {free.length > 0 && (
        <ul className="flex flex-col gap-1 text-sm" aria-label="Money free to use">
          {free.map((c) => (
            <li key={c.line_id}>
              KES {amount((Number(c.open) - Number(c.held)).toFixed(2))} · {c.document} · {c.date}
              {c.branch_id !== siteId && (
                <span className="font-semibold">
                  {" "}
                  · received at {c.branch_name ?? "another branch"}: a Balance approver here
                  confirms it
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
      {b.overdue.length > 0 && (
        <div role="alert" className="rounded-card bg-warning-50 px-4 py-3 text-sm">
          <p className="font-bold">The customer has overdue invoices</p>
          <ul>
            {b.overdue.map((o) => (
              <li key={o.line_id}>
                {o.document}: KES {amount(o.balance_due)}, due {o.due_date}
              </li>
            ))}
          </ul>
          <p className="mt-1">
            Use the money on these first. Using it on this order needs a reason and the head of
            branch.
          </p>
        </div>
      )}
      {b.hold_over && (
        <p className="text-sm">The order&apos;s 4-hour hold ran out: confirm it again first.</p>
      )}
      {mayUse && <UseBalanceForm balance={b} />}
      {b.holds.length > 0 && (
        <ul className="flex flex-col gap-2" aria-label="Balance holds">
          {b.holds.map((h) => (
            <HoldRow key={h.id} hold={h} />
          ))}
        </ul>
      )}
    </section>
  );
}
