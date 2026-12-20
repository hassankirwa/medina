//! Review and confirm (design O3): what confirming will do now, before it happens. Each line's
//! price and where it comes from, whether stock is free to hold it (fully, partly with the short
//! units backordered or cancelled, or not at all), the credit check with the reason an exception
//! needs, the licence, the totals, and the "When you press Confirm" summary. Confirm sends one
//! Idempotency-Key, so a retry returns the same order. A draft, or an order whose 4-hour hold
//! ran out, is reviewed here.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { AlertTriangle, CheckCircle2 } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { formatKes, fromMicro, toMicro } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useConfirmOrder, useSalesOrder, type SalesOrder } from "./api";
import {
  confirmOutcome,
  ORDER_ERROR,
  PRICE_SOURCE_LABEL,
  reasonsNeeded,
  salesAccess,
} from "./orders";
import { ChannelLabel, OrderStaleNotice, OrderStatusPill } from "./parts";
import { OpenCallBar } from "../telesales/CallBar";
import { SalesShell } from "./SalesShell";
import { useCurrentMe } from "../me/MeContext";

const BLOCKER: Record<string, string> = {
  NO_PRICE: "A line has no price at this customer's level. Remove it or ask finance to price it.",
  NOT_GENERAL_SALE:
    "This customer is a retail outlet: it buys general sale products only. Remove the marked lines.",
  CUSTOMER_ON_HOLD: "The customer is on hold: the order stays a draft until the hold is released.",
  CUSTOMER_BLOCKED: "The customer is blocked: no new orders.",
};

export function ReviewPage({ id }: { id: string }) {
  const order = useSalesOrder(id);
  return (
    <SalesShell crumbs={[{ label: order.data?.reference ?? "Order" }, { label: "Review" }]}>
      {order.isPending ? (
        <Loading />
      ) : order.error ? (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <ErrorNotice error={order.error} friendly={ORDER_ERROR} />
          <Link to="/sales/orders" className="btn btn-outline">
            Back to orders
          </Link>
        </div>
      ) : order.data.status === "draft" || order.data.hold_expired ? (
        <Review key={order.data.version} order={order.data} onReload={() => void order.refetch()} />
      ) : (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <h1 className="text-xl font-bold">{order.data.reference} is already confirmed</h1>
          <Link to="/sales/orders/$orderId" params={{ orderId: id }} className="btn btn-outline">
            Open the order
          </Link>
        </div>
      )}
    </SalesShell>
  );
}

function Review({ order: o, onReload }: { order: SalesOrder; onReload: () => void }) {
  const me = useCurrentMe();
  const may = salesAccess(me).confirm(o.site.id);
  const navigate = useNavigate();
  const confirm = useConfirmOrder(o.id);
  const idem = useIdempotencyKey();
  const [creditReason, setCreditReason] = useState("");
  const [licenceReason, setLicenceReason] = useState("");
  const [errors, setErrors] = useState<{ credit?: string; licence?: string }>({});
  const p = o.preview;
  const needs = reasonsNeeded(o);
  const outcome = confirmOutcome(o);
  const stale = confirm.error?.code === "VERSION_CONFLICT";

  const submit = () => {
    const found: typeof errors = {};
    if (needs.credit && !creditReason.trim())
      found.credit = "Say why the customer should go over the limit.";
    if (needs.licence && !licenceReason.trim())
      found.licence = "Say why the order should go ahead.";
    setErrors(found);
    if (found.credit || found.licence) return;
    confirm.mutate(
      {
        key: idem.key(),
        body: {
          expected_version: o.version,
          credit_reason: needs.credit ? creditReason.trim() : null,
          licence_reason: needs.licence ? licenceReason.trim() : null,
        },
      },
      {
        onSuccess: (done) => {
          idem.renew();
          void navigate({ to: "/sales/orders/$orderId", params: { orderId: done.id } });
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
          const f: typeof errors = {};
          for (const x of err.fields) {
            if (x.field === "credit_reason") f.credit = x.message;
            if (x.field === "licence_reason") f.licence = x.message;
          }
          setErrors(f);
        },
      },
    );
  };

  if (!p)
    return (
      <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
        <h1 className="text-xl font-bold">Nothing to review yet</h1>
        <p>Add lines to the draft first.</p>
        <Link
          to="/sales/orders/$orderId/edit"
          params={{ orderId: o.id }}
          className="btn btn-outline"
        >
          Edit {o.reference}
        </Link>
      </div>
    );

  const usedNow = fromMicro(
    (toMicro(p.credit?.balance) ?? 0n) + (toMicro(p.credit?.open_orders) ?? 0n),
    2,
  );
  const overBy = p.credit ? fromMicro(-(toMicro(p.credit.available_after) ?? 0n), 2) : null;
  const exceptions = p.exceptions.length > 0;
  const paymentOnly = exceptions && p.exceptions.every((kind) => kind === "payment");

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-5">
      <OpenCallBar customerId={o.customer_id} orderId={o.id} />
      <header className="flex flex-col gap-1">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Review {o.reference} · {o.customer_name}
          </h1>
          <OrderStatusPill status={o.status} hold={o.hold_expired} />
        </div>
        <p className="flex flex-wrap items-center gap-x-2">
          <ChannelLabel channel={o.channel} /> · {o.site.name} ·{" "}
          {o.fulfilment === "collect"
            ? "collect at branch"
            : `deliver ${o.requested_delivery_on ? formatDate(o.requested_delivery_on) : "on the next run"}`}
        </p>
        {o.hold_expired && (
          <p
            role="alert"
            className="mt-2 rounded-control bg-warning-50 px-3 py-2 text-sm font-semibold text-warning"
          >
            The 4-hour hold ran out before approval and its stock went back. Confirming again checks
            stock and prices anew and asks for approval again.
          </p>
        )}
      </header>

      {stale && <OrderStaleNotice onReload={onReload} error={confirm.error ?? undefined} />}
      {confirm.error && !stale && !confirm.error.fields.length && (
        <ErrorNotice error={confirm.error} friendly={ORDER_ERROR} />
      )}
      {p.blockers.length > 0 && (
        <ul role="alert" className="flex flex-col gap-2">
          {p.blockers.map((b) => (
            <li
              key={b}
              className="flex items-start gap-2 rounded-control bg-danger-50 px-3 py-2 text-sm font-semibold text-danger"
            >
              <AlertTriangle aria-hidden className="mt-0.5 size-4 shrink-0" /> {BLOCKER[b] ?? b}
            </li>
          ))}
        </ul>
      )}

      <section aria-labelledby="check-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="check-heading" className="text-lg font-bold">
          Line check
        </h2>
        <div className="mt-3 overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[46rem] border-collapse text-sm">
            <caption className="sr-only">What confirming does to each line</caption>
            <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
              <tr>
                <th scope="col" className="px-3 py-2">
                  Line
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Qty
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Price
                </th>
                <th scope="col" className="px-3 py-2">
                  Price source
                </th>
                <th scope="col" className="px-3 py-2">
                  Stock result
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Amount
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {o.lines.map((l) => {
                const pl = p.lines.find((x) => x.line_no === l.line_no);
                const override = l.override_price != null;
                return (
                  <tr key={l.line_no} data-testid="review-line">
                    <td className="px-3 py-2.5">
                      {l.sku_label} · {l.unit_code}
                      {pl?.not_general_sale && (
                        <span className="block text-xs font-semibold text-danger">
                          Not general sale: a retail outlet may not buy it
                        </span>
                      )}
                    </td>
                    <td className="px-3 py-2.5 text-right tabular-nums">
                      {l.quantity} {l.unit_code}
                    </td>
                    <td className="px-3 py-2.5 text-right tabular-nums">
                      {pl?.unit_price ? formatKes(pl.unit_price) : "—"}
                    </td>
                    <td className="px-3 py-2.5">
                      {override ? (
                        <>
                          Override
                          <span className="block text-xs text-warning">
                            list {pl?.list_price ? formatKes(pl.list_price) : "—"} · needs approval
                          </span>
                        </>
                      ) : pl?.source ? (
                        (PRICE_SOURCE_LABEL[pl.source] ?? pl.source)
                      ) : (
                        <span className="font-semibold text-danger">No price</span>
                      )}
                    </td>
                    <td className="px-3 py-2.5">
                      {!pl ? (
                        "—"
                      ) : pl.would_short === 0 ? (
                        <span className="font-semibold text-success">Fully reserved</span>
                      ) : (
                        <>
                          <span className="font-semibold text-warning">
                            {pl.would_reserve > 0
                              ? `Partly · ${pl.would_reserve} of ${l.quantity}`
                              : "No stock free"}
                          </span>
                          <span className="block text-xs">
                            {pl.would_short} {l.unit_code}{" "}
                            {l.if_short === "cancel" ? "cancelled" : "backordered"}
                          </span>
                        </>
                      )}
                    </td>
                    <td className="px-3 py-2.5 text-right tabular-nums">
                      {pl?.line_total ? formatKes(pl.line_total) : "—"}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        <p className="mt-2 text-xs text-ink-subtle">
          Stock is taken earliest expiry first. To change a short line&apos;s choice, edit the
          draft.
        </p>
      </section>

      <div className="grid gap-5 md:grid-cols-2">
        {p.credit ? (
          <section
            aria-labelledby="credit-heading"
            className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
          >
            <h2 id="credit-heading" className="text-lg font-bold">
              Credit check
            </h2>
            <dl className="grid grid-cols-[1fr_auto] gap-x-4 gap-y-1.5 text-sm tabular-nums">
              <dt>Credit used now</dt>
              <dd>{formatKes(usedNow)}</dd>
              <dt>This order</dt>
              <dd>{formatKes(p.credit.this_order)}</dd>
              <dt className="font-semibold">After confirm</dt>
              <dd className="font-semibold">{formatKes(p.credit.used_after)}</dd>
              <dt>Limit</dt>
              <dd>{formatKes(p.credit.limit)}</dd>
            </dl>
            {p.credit.over_limit ? (
              <>
                <p className="font-semibold text-danger">Over the limit by {formatKes(overBy)}</p>
                <Field label="Reason for credit exception" error={errors.credit}>
                  {(f) => (
                    <textarea
                      {...f}
                      maxLength={500}
                      className={clsx(inputClass, "min-h-20 py-2")}
                      value={creditReason}
                      onChange={(e) => setCreditReason(e.target.value)}
                    />
                  )}
                </Field>
              </>
            ) : (
              <p className="flex items-center gap-1.5 font-semibold text-success">
                <CheckCircle2 aria-hidden className="size-4" /> Within the limit
              </p>
            )}
          </section>
        ) : (
          <section aria-labelledby="credit-heading" className="glass px-5 py-5 sm:px-7">
            <h2 id="credit-heading" className="text-lg font-bold">
              Credit check
            </h2>
            <p className="mt-2 text-sm">Cash customer: no credit check.</p>
          </section>
        )}

        <section
          aria-labelledby="totals-heading"
          className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
        >
          <h2 id="totals-heading" className="text-lg font-bold">
            Totals
          </h2>
          <dl className="grid grid-cols-[1fr_auto] gap-x-4 gap-y-1.5 text-sm tabular-nums">
            <dt>Subtotal</dt>
            <dd>{formatKes(p.total)}</dd>
            <dt>VAT</dt>
            <dd data-testid="review-vat">{formatKes(p.vat)}</dd>
            <dt className="font-bold">Order total incl. VAT</dt>
            <dd className="font-bold" data-testid="review-total">
              {formatKes(p.total_with_vat)}
            </dd>
          </dl>
          {needs.licence && (
            <Field label="Reason to sell with an expired licence" error={errors.licence}>
              {(f) => (
                <textarea
                  {...f}
                  maxLength={500}
                  className={clsx(inputClass, "min-h-20 py-2")}
                  value={licenceReason}
                  onChange={(e) => setLicenceReason(e.target.value)}
                />
              )}
            </Field>
          )}
        </section>
      </div>

      {outcome && (
        <section
          aria-labelledby="outcome-heading"
          className="glass px-5 py-5 sm:px-7"
          data-testid="what-happens"
        >
          <h2 id="outcome-heading" className="text-lg font-bold">
            When you press Confirm
          </h2>
          <ul className="mt-2 list-disc space-y-1 pl-5">
            <li>{outcome.stock}</li>
            {outcome.approvals && (
              <li className="font-semibold text-warning">{outcome.approvals}</li>
            )}
            <li>{outcome.hold}</li>
          </ul>
        </section>
      )}

      <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
        {o.status === "draft" && (
          <Link
            to="/sales/orders/$orderId/edit"
            params={{ orderId: o.id }}
            className="btn btn-outline"
          >
            ← Back to edit
          </Link>
        )}
        <button
          type="button"
          className="btn btn-primary"
          disabled={!may || p.blockers.length > 0 || confirm.isPending}
          onClick={submit}
        >
          {confirm.isPending
            ? "Confirming…"
            : exceptions
              ? paymentOnly
                ? "Confirm & send to finance"
                : "Confirm & send for approval"
              : "Confirm order"}
        </button>
      </div>
      {!may && (
        <p className="text-right text-sm text-ink-subtle">
          Confirming needs sales order rights at {o.site.name}.
        </p>
      )}
    </div>
  );
}
