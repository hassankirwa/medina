//! Approval (design O5, phone O5p): why an order waits (each exception with its detail and the
//! requester's reason), the customer's standing, and one decision with a comment. Approving
//! decides every pending exception this approver may decide, one request each with its own
//! Idempotency-Key; rejecting sends the order back to draft and releases its stock. A comment is
//! needed to reject, and to approve a credit or licence exception. The maker never decides
//! their own order (four-eyes); an order whose hold ran out is confirmed again first.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, X } from "lucide-react";
import { useRef, useState } from "react";
import type { ApiError } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { newIdempotencyKey } from "../../lib/idempotency";
import { useCustomer } from "../customers/api";
import { CreditStrip } from "../customers/CustomerCredit";
import { CustomerStatusPill } from "../customers/CustomersPage";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useDecideException, useSalesOrder, type OrderException, type SalesOrder } from "./api";
import {
  awaitingPayment,
  commentRequired,
  detailOf,
  EXCEPTION_LABEL,
  holdTime,
  onlyPayment,
  ORDER_ERROR,
  pending,
  percentChange,
  stamp,
} from "./orders";
import { OrderStaleNotice, OrderStatusPill } from "./parts";
import { SalesShell } from "./SalesShell";

export function ApprovalPage({ id }: { id: string }) {
  const order = useSalesOrder(id);
  return (
    <SalesShell
      tab="orders"
      crumbs={[
        ...(order.data
          ? [{ label: order.data.reference, to: `/sales/orders/${order.data.id}` }]
          : []),
        { label: "Approval" },
      ]}
    >
      {order.isPending ? (
        <Loading />
      ) : order.error ? (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <h1 className="text-xl font-bold">
            {order.error.status === 404 ? "Order not found" : "Couldn't load this order"}
          </h1>
          <ErrorNotice error={order.error} friendly={ORDER_ERROR} />
          <Link to="/sales/orders" className="btn btn-outline">
            Back to orders
          </Link>
        </div>
      ) : (
        <Approval order={order.data} onReload={() => void order.refetch()} />
      )}
    </SalesShell>
  );
}

function Approval({ order: o, onReload }: { order: SalesOrder; onReload: () => void }) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const decide = useDecideException(o.id);
  const customer = useCustomer(o.customer_id);
  const [comment, setComment] = useState("");
  const [commentError, setCommentError] = useState<string | null>(null);
  const [error, setError] = useState<ApiError | null>(null);
  const [busy, setBusy] = useState(false);
  // One key per exception and decision: a retry of the same intent replays, a new one doesn't.
  const keys = useRef(new Map<string, string>());
  const keyFor = (e: OrderException, d: string) => {
    const k = `${e.id}:${d}`;
    if (!keys.current.has(k)) keys.current.set(k, newIdempotencyKey());
    return keys.current.get(k)!;
  };

  const waiting = pending(o);
  const mine = waiting.filter((e) => e.can_decide);
  const maker = o.created_by === me.user_id || waiting.some((e) => e.requested_by === me.user_id);
  const open = o.status === "awaiting_approval" && !o.hold_expired;
  const canAct = open && mine.length > 0;
  const stale = error?.code === "VERSION_CONFLICT";

  // Finance confirming a pay-first order: the comment is the payment reference.
  const payment = mine.length > 0 && onlyPayment(mine.map((e) => e.kind));

  const run = async (decision: "approve" | "reject") => {
    const kinds = mine.map((e) => e.kind);
    if (commentRequired(kinds, decision) && !comment.trim()) {
      setCommentError(
        decision === "reject"
          ? "Say why: the requester reads it."
          : payment
            ? "Enter the payment reference (M-Pesa code, cheque or bank reference)."
            : "Approving a credit or licence exception needs a comment.",
      );
      return;
    }
    setCommentError(null);
    setError(null);
    setBusy(true);
    let version = o.version;
    try {
      // Rejecting one exception rejects the order: one request is enough.
      for (const e of decision === "reject" ? mine.slice(0, 1) : mine) {
        const k = keyFor(e, decision);
        try {
          const done = await decide.mutateAsync({
            exceptionId: e.id,
            key: k,
            body: { decision, expected_version: version, comment: comment.trim() || null },
          });
          keys.current.delete(`${e.id}:${decision}`);
          version = done.version;
        } catch (err) {
          const api = err as ApiError;
          if (api.status >= 400 && api.status < 500) keys.current.delete(`${e.id}:${decision}`);
          const field = api.fields?.find((f) => f.field === "comment");
          if (field) setCommentError(field.message);
          else setError(api);
          return;
        }
      }
      void navigate({ to: "/sales/orders/$orderId", params: { orderId: o.id } });
    } finally {
      setBusy(false);
    }
  };

  const approveLabel = payment
    ? "Confirm paid in full"
    : mine.length > 1
      ? mine.length === 2
        ? "Approve both"
        : "Approve all"
      : "Approve";

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-5">
      <header className="glass flex flex-col gap-2 px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            {awaitingPayment(o) ? "Confirm payment for" : "Approve"} {o.reference}
          </h1>
          <OrderStatusPill status={o.status} hold={o.hold_expired} payment={awaitingPayment(o)} />
        </div>
        <p className="text-sm text-ink-muted">
          Requested by {waiting[0]?.requested_by_name ?? o.created_by_name}
          {o.confirmed_at ? ` · ${stamp(o.confirmed_at)}` : ""} · {o.site.name}
          {o.status === "awaiting_approval" && !o.hold_expired
            ? ` · stock held until ${holdTime(o.hold_expires_at)}`
            : ""}
        </p>
        {o.hold_expired && (
          <p role="status" className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
            {ORDER_ERROR.HOLD_EXPIRED}
          </p>
        )}
        {o.status !== "awaiting_approval" && (
          <p role="status" className="text-sm text-ink-muted">
            Nothing waits for a decision on this order now.{" "}
            <Link to="/sales/orders/$orderId" params={{ orderId: o.id }} className="link">
              Open {o.reference}
            </Link>
          </p>
        )}
      </header>

      <section aria-labelledby="why-heading" className="glass min-w-0 px-5 py-5 sm:px-7">
        <h2 id="why-heading" className="text-lg font-bold">
          Why approval is needed
        </h2>
        <ul className="mt-3 flex flex-col divide-y divide-line">
          {o.exceptions
            .filter((e) => e.status !== "void")
            .map((e) => (
              <li
                key={e.id}
                data-testid="approval-exception"
                className="grid gap-2 py-3 md:grid-cols-[11rem_minmax(0,1fr)_minmax(0,1fr)] md:gap-4"
              >
                <div>
                  <p className="font-semibold">{EXCEPTION_LABEL[e.kind]}</p>
                  {e.status !== "pending" && (
                    <p
                      className={clsx(
                        "text-xs font-semibold",
                        e.status === "approved" ? "text-success" : "text-danger",
                      )}
                    >
                      {e.status === "approved" ? "Approved" : "Rejected"}
                      {e.decided_by_name ? ` by ${e.decided_by_name}` : ""}
                    </p>
                  )}
                </div>
                <ExceptionDetail order={o} exception={e} />
                <p className="text-sm text-ink-muted">
                  <span className="sr-only">Requester&apos;s reason: </span>“{e.reason}”
                  {e.comment && (
                    <span className="mt-1 block text-ink">Decision comment: “{e.comment}”</span>
                  )}
                </p>
              </li>
            ))}
        </ul>
      </section>

      <div className="grid gap-5 md:grid-cols-2">
        <section aria-labelledby="context-heading" className="glass flex flex-col gap-3 px-5 py-5">
          <h2 id="context-heading" className="text-lg font-bold">
            Customer context
          </h2>
          <p className="flex flex-wrap items-center gap-2">
            <Link
              to="/customers/$customerId"
              params={{ customerId: o.customer_id }}
              className="link"
            >
              {o.customer_name}
            </Link>
            {customer.data && <CustomerStatusPill status={customer.data.status} />}
          </p>
          {customer.data && (
            <CreditStrip
              credit={customer.data.credit}
              walkIn={customer.data.customer_type === "walk_in"}
            />
          )}
          {customer.error && <ErrorNotice error={customer.error} />}
          <p className="flex justify-between border-t border-line pt-3 font-semibold">
            <span>Order total incl. VAT</span>
            <span className="tabular-nums">{formatKes(o.total_with_vat)}</span>
          </p>
        </section>

        <section aria-labelledby="decision-heading" className="glass flex flex-col gap-3 px-5 py-5">
          <h2 id="decision-heading" className="text-lg font-bold">
            Decision
          </h2>
          {maker && open ? (
            <p role="status" className="rounded-control bg-brand-50 px-4 py-3 text-sm">
              You created this. Another approver must decide.
            </p>
          ) : open && mine.length === 0 && waiting.length > 0 ? (
            <p role="status" className="text-sm text-ink-muted">
              Your roles don&apos;t let you decide these. Waiting for{" "}
              {waiting.map((e) => EXCEPTION_LABEL[e.kind].toLowerCase()).join(" and ")} approval.
            </p>
          ) : null}
          <div className="flex flex-col gap-1.5">
            <label htmlFor="decision-comment" className="text-sm font-semibold">
              {payment ? "Payment reference" : "Comment"}
            </label>
            <textarea
              id="decision-comment"
              rows={3}
              value={comment}
              disabled={!canAct}
              onChange={(e) => setComment(e.target.value)}
              aria-invalid={commentError ? true : undefined}
              aria-describedby={commentError ? "decision-comment-err" : undefined}
              className="w-full rounded-control border border-line bg-white px-3 py-2 text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 disabled:bg-canvas aria-[invalid=true]:border-danger"
            />
            {commentError && (
              <p id="decision-comment-err" role="alert" className="text-sm text-danger">
                {commentError}
              </p>
            )}
          </div>
          {stale && <OrderStaleNotice onReload={onReload} error={error ?? undefined} />}
          {error && !stale && <ErrorNotice error={error} friendly={ORDER_ERROR} />}
          <div className="flex flex-col gap-2 sm:flex-row">
            <button
              type="button"
              className="btn btn-primary sm:flex-1"
              disabled={!canAct || busy}
              onClick={() => void run("approve")}
            >
              <Check aria-hidden className="size-4" /> {approveLabel}
            </button>
            <button
              type="button"
              className="btn btn-danger-outline sm:flex-1"
              disabled={!canAct || busy}
              onClick={() => void run("reject")}
            >
              <X aria-hidden className="size-4" /> Reject
            </button>
          </div>
          <p className="text-xs text-ink-subtle">
            Rejecting sends the order back to draft and releases its stock.
          </p>
        </section>
      </div>
    </div>
  );
}

function ExceptionDetail({
  order: o,
  exception: e,
}: {
  order: SalesOrder;
  exception: OrderException;
}) {
  const d = detailOf(e);
  const s = (k: string) => (d[k] == null ? null : String(d[k]));
  if (e.kind === "price") {
    const line = o.lines.find((l) => l.line_no === e.line_no);
    const change = percentChange(s("list_price"), s("price"));
    return (
      <div className="text-sm">
        <p>
          {line?.sku_label ?? "Line"} · {s("unit_code") ?? line?.unit_code} ×{" "}
          {s("quantity") ?? line?.quantity}
        </p>
        <p className="tabular-nums">
          List {s("list_price") ?? "—"} → requested <strong>{s("price")}</strong>
          {change ? ` (${change})` : ""}
          {d.below_minimum ? " · below branch minimum" : ""}
        </p>
      </div>
    );
  }
  if (e.kind === "credit")
    return (
      <div className="text-sm tabular-nums">
        <p>
          Limit {s("limit") ?? "—"} · after this order {s("used_after") ?? "—"}
        </p>
        <p>
          Over by <strong>{formatKes(s("over_by") ?? "0.00")}</strong>
        </p>
      </div>
    );
  if (e.kind === "payment")
    return (
      <div className="text-sm tabular-nums">
        <p>
          To be paid in full before delivery:{" "}
          <strong>{formatKes(s("amount_due") ?? "0.00")}</strong> (incl. VAT)
        </p>
      </div>
    );
  return (
    <p className="text-sm">
      Licence {s("licence") ?? ""} expired {s("expires_on") ? formatDate(s("expires_on")!) : "—"}
    </p>
  );
}
