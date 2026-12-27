//! "Payment" on the order page (plan `finance-revision` section 6, F4): whether the customer
//! pays first and what is still to pay; one form to pay it with the customer's balance, one or
//! more M-Pesa codes and cash (change given back or kept on account), saved all or none on one
//! receipt; the order's receipts with Undo (a reason); and, for the head of branch, letting a
//! cash order go before payment.

import clsx from "clsx";
import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { ReasonDialog } from "../../sales/parts";
import { amount } from "../finance";
import {
  kes,
  METHOD_LABEL,
  PAY_ERROR,
  payAccess,
  paySums,
  RELEASE_LABEL,
  useOrderPayment,
  useReleaseOrder,
  useTakePayment,
  useTakings,
  useUndoTaking,
  type OrderPayment,
  type PayAccess,
  type PaymentTaking,
  type ReleaseKind,
} from "./api";

interface CodeRow {
  code: string;
  amount: string;
}

function TakeForm({
  pay,
  access,
  onTaken,
}: {
  pay: OrderPayment;
  access: PayAccess;
  onTaken: (t: PaymentTaking) => void;
}) {
  const take = useTakePayment(pay.order_id);
  const idem = useIdempotencyKey();
  const [balance, setBalance] = useState("");
  const [codes, setCodes] = useState<CodeRow[]>([]);
  const [cash, setCash] = useState("");
  const [keepChange, setKeepChange] = useState(false);
  const sums = paySums(pay.due, { balance, mpesa: codes.map((c) => c.amount), cash });
  const field = (name: string) =>
    take.error?.fields.find((f) => f.field === name || f.field.startsWith(`${name}[`))?.message;
  const setCode = (i: number, patch: Partial<CodeRow>) =>
    setCodes((all) => all.map((c, j) => (j === i ? { ...c, ...patch } : c)));
  const nothing = !balance.trim() && !cash.trim() && !codes.some((c) => c.code.trim());

  const submit = () =>
    take.mutate(
      {
        body: {
          balance: balance.trim() || null,
          mpesa_codes: codes.map((c) => c.code.trim()).filter(Boolean),
          cash: cash.trim() || null,
          keep_change: keepChange,
        },
        idem: idem.key(),
      },
      {
        onSuccess: (t) => {
          onTaken(t);
          setBalance("");
          setCodes([]);
          setCash("");
          setKeepChange(false);
          idem.renew();
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) idem.renew();
        },
      },
    );

  return (
    <form
      aria-label="Take payment"
      className="flex flex-col gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      {access.balance && (
        <TextField
          label="From the customer's balance (KES)"
          inputMode="decimal"
          value={balance}
          onChange={setBalance}
          error={field("balance")}
        />
      )}
      {access.codes && (
        <fieldset className="flex flex-col gap-2">
          <legend className="text-sm font-semibold">M-Pesa payments</legend>
          {codes.map((c, i) => (
            <div key={i} className="grid grid-cols-[minmax(0,2fr)_minmax(0,1fr)_auto] gap-2">
              <TextField
                label={`M-Pesa code ${i + 1}`}
                value={c.code}
                onChange={(v) => setCode(i, { code: v })}
                hint="Or paste the whole message"
              />
              <TextField
                label="Amount (KES)"
                inputMode="decimal"
                value={c.amount}
                onChange={(v) => setCode(i, { amount: v })}
                hint="As the customer says"
              />
              <button
                type="button"
                className="btn btn-ghost self-center"
                aria-label={`Remove M-Pesa code ${i + 1}`}
                onClick={() => setCodes((all) => all.filter((_, j) => j !== i))}
              >
                <Trash2 aria-hidden className="size-4" />
              </button>
            </div>
          ))}
          {field("mpesa_codes") && (
            <p role="alert" className="text-sm text-danger">
              {field("mpesa_codes")}
            </p>
          )}
          <button
            type="button"
            className="btn btn-ghost self-start"
            onClick={() => setCodes((all) => [...all, { code: "", amount: "" }])}
          >
            <Plus aria-hidden className="size-4" /> Add an M-Pesa code
          </button>
        </fieldset>
      )}
      <TextField
        label="Cash handed over (KES)"
        inputMode="decimal"
        value={cash}
        onChange={setCash}
        error={field("cash")}
      />
      <dl className="bg-surface-muted grid grid-cols-3 gap-2 rounded-card px-3 py-2 text-sm">
        <div>
          <dt className="text-ink-subtle">Paid now</dt>
          <dd className="font-semibold" data-testid="pay-paid">
            KES {amount(kes(sums.paid))}
          </dd>
        </div>
        <div>
          <dt className="text-ink-subtle">Change</dt>
          <dd className="font-semibold" data-testid="pay-change">
            KES {amount(kes(sums.change))}
          </dd>
        </div>
        <div>
          <dt className="text-ink-subtle">Still left</dt>
          <dd
            className={clsx("font-semibold", sums.left > 0 && "text-danger")}
            data-testid="pay-left"
          >
            KES {amount(kes(sums.left))}
          </dd>
        </div>
      </dl>
      {sums.change > 0 && (
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={keepChange}
            onChange={(e) => setKeepChange(e.target.checked)}
          />
          Keep the change on the customer&apos;s account instead of giving it back
        </label>
      )}
      {take.error && !take.error.fields.length && (
        <ErrorNotice error={take.error} friendly={PAY_ERROR} />
      )}
      <button
        type="submit"
        className="btn btn-primary self-start"
        disabled={nothing || take.isPending}
      >
        {take.isPending ? "Taking payment…" : "Take payment"}
      </button>
    </form>
  );
}

/** A receipt: its reference, how it was paid, change, and Undo while goods are still here. */
function TakingRow({ taking: t, mayUndo }: { taking: PaymentTaking; mayUndo: boolean }) {
  const undo = useUndoTaking();
  const idem = useIdempotencyKey();
  const [undoing, setUndoing] = useState(false);
  const undone = t.status === "undone";
  return (
    <li data-testid="payment-taking" className="flex flex-col gap-1 border-t border-line pt-2">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-semibold">{t.reference}</span>
        <span
          className={clsx(
            "rounded-full px-2 py-0.5 text-xs",
            undone ? "bg-surface-muted" : "bg-success-50 text-success",
          )}
        >
          {undone ? "Undone" : "Paid"}
        </span>
        <span className="text-xs text-ink-subtle">
          {t.taken_by_name ?? "—"}, {formatDateTime(t.taken_at)}
        </span>
      </div>
      <ul className="text-sm">
        {t.lines.map((l) => (
          <li key={l.line_no}>
            {METHOD_LABEL[l.method] ?? l.method}: KES {amount(l.amount)}
            {l.payment_code && ` · ${l.payment_code}`}
            {l.tendered && l.tendered !== l.amount && ` (handed over KES ${amount(l.tendered)})`}
          </li>
        ))}
      </ul>
      {t.change_given !== "0.00" && (
        <p className="text-sm">Change given back: KES {amount(t.change_given)}</p>
      )}
      {t.on_account !== "0.00" && (
        <p className="text-sm">Kept on the customer&apos;s account: KES {amount(t.on_account)}</p>
      )}
      {undone && (
        <p className="text-sm text-ink-subtle">
          Undone by {t.undone_by_name ?? "—"}: {t.undo_reason}. The money stays on the
          customer&apos;s account.
        </p>
      )}
      {!undone && mayUndo && (
        <button
          type="button"
          className="btn btn-danger-outline self-start"
          onClick={() => setUndoing(true)}
        >
          Undo
        </button>
      )}
      {undoing && (
        <ReasonDialog
          title={`Undo ${t.reference}`}
          description="The money stays on the customer's account and the order is unpaid again."
          action="Undo the payment"
          pending={undo.isPending}
          error={null}
          onSubmit={(reason) =>
            undo.mutate(
              { taking: t, reason, idem: idem.key() },
              {
                onSuccess: () => setUndoing(false),
                onSettled: () => idem.renew(),
              },
            )
          }
          onClose={() => setUndoing(false)}
        />
      )}
      {undo.error && <ErrorNotice error={undo.error} friendly={PAY_ERROR} />}
    </li>
  );
}

function Releases({ pay }: { pay: OrderPayment }) {
  const release = useReleaseOrder(pay.order_id);
  const [kind, setKind] = useState<ReleaseKind | null>(null);
  const kinds = (["hand_over_early", "deliver_on_credit"] as const).filter(
    (k) => !pay.releases.includes(k),
  );
  if (!kinds.length) return null;
  return (
    <div className="flex flex-wrap gap-2">
      {kinds.map((k) => (
        <button key={k} type="button" className="btn btn-outline" onClick={() => setKind(k)}>
          {k === "hand_over_early" ? "Hand over before payment" : "Deliver on credit"}
        </button>
      ))}
      {release.error && <ErrorNotice error={release.error} friendly={PAY_ERROR} />}
      {kind && (
        <ReasonDialog
          title={kind === "hand_over_early" ? "Hand over before payment" : "Deliver on credit"}
          description={`${pay.customer_name} still has KES ${amount(pay.due)} to pay. This shows on finance's list for the day.`}
          action={kind === "hand_over_early" ? "Let it go now" : "Deliver on credit"}
          pending={release.isPending}
          error={release.error}
          onSubmit={(reason) =>
            release.mutate({ kind, reason }, { onSuccess: () => setKind(null) })
          }
          onClose={() => setKind(null)}
        />
      )}
    </div>
  );
}

/** The order page's "Payment" card: nothing for a draft or cancelled order, or without rights. */
export function TakePaymentPanel({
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
  const payment = useOrderPayment(orderId, shown);
  const takings = useTakings(orderId, shown);
  const [taken, setTaken] = useState<PaymentTaking | null>(null);
  if (!shown || payment.isPending) return null;
  if (payment.error) {
    return payment.error.status === 403 ? null : (
      <section className="glass px-5 py-4">
        <ErrorNotice error={payment.error} friendly={PAY_ERROR} />
      </section>
    );
  }
  const p = payment.data;
  const access = payAccess(me, siteId);
  const owes = !p.paid && Number(p.due) > 0;
  return (
    <section
      aria-labelledby="payment-heading"
      data-testid="order-payment"
      className="glass flex flex-col gap-3 px-5 py-5"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="payment-heading" className="text-xl font-bold">
          Payment
        </h2>
        <span
          data-testid="payment-status"
          className={clsx(
            "rounded-full px-2.5 py-0.5 text-sm font-semibold",
            p.paid ? "bg-success-50 text-success" : "bg-warning-50",
          )}
        >
          {p.paid ? "Paid" : `KES ${amount(p.due)} still to pay`}
        </span>
      </div>
      <p className="text-sm text-ink-subtle">
        {p.cash_terms
          ? "This customer pays before the goods are handed over."
          : "This customer buys on account."}
      </p>
      {p.releases.length > 0 && (
        <ul className="text-sm">
          {p.releases.map((r) => (
            <li key={r} className="font-semibold">
              {RELEASE_LABEL[r] ?? r}
            </li>
          ))}
        </ul>
      )}
      {taken && (
        <div role="status" className="rounded-card bg-success-50 px-4 py-3 text-sm">
          <p className="font-bold">
            Receipt {taken.reference}: KES {amount(taken.due)} paid
          </p>
          <ul>
            {taken.lines.map((l) => (
              <li key={l.line_no}>
                {METHOD_LABEL[l.method] ?? l.method}: KES {amount(l.amount)}
                {l.payment_code && ` · ${l.payment_code}`}
              </li>
            ))}
          </ul>
          {taken.change_given !== "0.00" && (
            <p className="font-semibold">Give back KES {amount(taken.change_given)} change</p>
          )}
          {taken.on_account !== "0.00" && (
            <p>KES {amount(taken.on_account)} kept on the customer&apos;s account</p>
          )}
        </div>
      )}
      {owes && access.take && <TakeForm pay={p} access={access} onTaken={setTaken} />}
      {owes && p.cash_terms && access.release && <Releases pay={p} />}
      {takings.data && takings.data.length > 0 && (
        <ul className="flex flex-col gap-2" aria-label="Payments taken">
          {takings.data.map((t) => (
            <TakingRow key={t.id} taking={t} mayUndo={access.take} />
          ))}
        </ul>
      )}
    </section>
  );
}
