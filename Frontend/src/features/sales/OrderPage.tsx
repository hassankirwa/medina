//! Order detail (design O4): the order's status and steps, each line's quantities (ordered,
//! reserved, backordered, cancelled) with its frozen price, source and the batches held, the
//! order's facts and activity. Actions follow the status: a draft is edited and confirmed; an
//! order waiting for approval has its hold extended or is decided on the approval page; an
//! order whose hold ran out is confirmed again; open quantities are cancelled with a reason.
//! Print and WhatsApp share the order (a draft as a quotation at today's prices, BD-57).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import {
  Check,
  Clock,
  FileText,
  HandCoins,
  MessageCircle,
  Pencil,
  Printer,
  ReceiptText,
  ShieldCheck,
} from "lucide-react";
import { useState } from "react";
import type { ApiError } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIdempotencyKey } from "../../lib/idempotency";
import { usePlainDocuments } from "./documentStyle";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Facts, Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useHandOver } from "../warehouse/api";
import { WAREHOUSE_ERROR, warehouseAccess } from "../warehouse/warehouse";
import {
  useCancelOrder,
  useExtendHold,
  useSalesOrder,
  type OrderLine,
  type SalesOrder,
} from "./api";
import {
  activity,
  holdTime,
  openUnits,
  ORDER_ERROR,
  pending,
  PRICE_SOURCE_LABEL,
  salesAccess,
  stamp,
  steps,
  whatsappLink,
  whatsappText,
} from "./orders";
import { ChannelLabel, OrderStaleNotice, OrderStatusPill, ReasonDialog } from "./parts";
import { SalesShell } from "./SalesShell";
import { invoiceAccess } from "../finance/invoices/invoices";

export function OrderPage({ id }: { id: string }) {
  const order = useSalesOrder(id);
  return (
    <SalesShell tab="orders" crumbs={[{ label: order.data?.reference ?? "Order" }]}>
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
        <OrderView order={order.data} onReload={() => void order.refetch()} />
      )}
    </SalesShell>
  );
}

type Cancelling = { line: OrderLine | null };

function OrderView({ order: o, onReload }: { order: SalesOrder; onReload: () => void }) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const { plain } = usePlainDocuments(o.customer_id);
  const draft = o.status === "draft";
  const waiting = o.status === "awaiting_approval";
  const reconfirm = waiting && o.hold_expired;
  const mayWrite = draft ? access.create(o.site.id) : access.confirm(o.site.id);
  const extend = useExtendHold(o.id);
  const cancel = useCancelOrder(o.id);
  const extendKey = useIdempotencyKey();
  const cancelKey = useIdempotencyKey();
  const [cancelling, setCancelling] = useState<Cancelling | null>(null);
  const error: ApiError | null = extend.error ?? null;
  const open = o.lines.some((l) => openUnits(l) > 0);
  const toDecide = pending(o);
  const cancelLabel = draft || waiting ? "Cancel order…" : "Cancel remainder…";
  const handOver = useHandOver(o.id);
  const handOverKey = useIdempotencyKey();
  // A collect order goes over the counter (G10): in one step when nothing is picked yet, or
  // from staging once the warehouse has picked and checked it (nothing staged or on the road).
  const mayHandOver =
    o.fulfilment === "collect" &&
    ["confirmed", "picking", "packed"].includes(o.status) &&
    o.lines.every((l) => l.staged_quantity === 0 && l.in_transit_quantity === 0) &&
    o.lines.some((l) => l.reserved_quantity + l.packed_quantity > 0) &&
    warehouseAccess(me).handOver(o.site.id);
  const stale =
    error?.code === "VERSION_CONFLICT" ||
    cancel.error?.code === "VERSION_CONFLICT" ||
    handOver.error?.code === "VERSION_CONFLICT";
  const hasNote = o.lines.some(
    (l) => l.packed_quantity + l.in_transit_quantity + l.delivered_quantity > 0,
  );
  const doHandOver = () =>
    handOver.mutate(
      { expected_version: o.version, key: handOverKey.key() },
      {
        onSuccess: () => handOverKey.renew(),
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) handOverKey.renew();
        },
      },
    );

  const seesInvoices = invoiceAccess(me).read;
  const doExtend = () =>
    extend.mutate(
      { expected_version: o.version, key: extendKey.key() },
      {
        onSuccess: () => extendKey.renew(),
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) extendKey.renew();
        },
      },
    );

  const doCancel = (reason: string) =>
    cancel.mutate(
      {
        key: cancelKey.key(),
        body: { expected_version: o.version, reason, line_no: cancelling?.line?.line_no ?? null },
      },
      {
        onSuccess: () => {
          cancelKey.renew();
          setCancelling(null);
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) cancelKey.renew();
          if (e.code === "VERSION_CONFLICT") setCancelling(null);
        },
      },
    );

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5">
      <header className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
        <div className="flex flex-col gap-3 lg:flex-row lg:items-start lg:justify-between">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{o.reference}</h1>
              <OrderStatusPill status={o.status} hold={o.hold_expired} />
            </div>
            <p className="mt-1">
              {o.customer_name} · {formatKes(o.total)}
              {draft && " at today's prices"}
            </p>
          </div>
          <div className="flex flex-wrap gap-2">
            {draft && access.create(o.site.id) && (
              <Link
                to="/sales/orders/$orderId/edit"
                params={{ orderId: o.id }}
                className="btn btn-outline"
              >
                <Pencil aria-hidden className="size-4" /> Edit
              </Link>
            )}
            {((draft && access.create(o.site.id)) || (reconfirm && access.confirm(o.site.id))) && (
              <Link
                to="/sales/orders/$orderId/review"
                params={{ orderId: o.id }}
                className="btn btn-primary"
              >
                {reconfirm ? "Confirm again" : "Review & confirm"}
              </Link>
            )}
            {waiting && toDecide.length > 0 && !o.hold_expired && (
              <Link
                to="/sales/orders/$orderId/approval"
                params={{ orderId: o.id }}
                className={clsx(
                  "btn",
                  toDecide.some((e) => e.can_decide) ? "btn-primary" : "btn-outline",
                )}
              >
                <ShieldCheck aria-hidden className="size-4" /> Approval
              </Link>
            )}
            {waiting && !o.hold_expired && access.confirm(o.site.id) && (
              <button
                type="button"
                className="btn btn-outline"
                onClick={doExtend}
                disabled={extend.isPending}
              >
                <Clock aria-hidden className="size-4" />
                {extend.isPending ? "Extending…" : "Extend reservation"}
              </button>
            )}
            {o.status !== "cancelled" && (draft || open) && mayWrite && (
              <button
                type="button"
                className="btn btn-danger-outline"
                onClick={() => setCancelling({ line: null })}
              >
                {cancelLabel}
              </button>
            )}
            {mayHandOver && (
              <button
                type="button"
                className="btn btn-primary"
                onClick={doHandOver}
                disabled={handOver.isPending}
              >
                <HandCoins aria-hidden className="size-4" />
                {handOver.isPending ? "Handing over…" : "Hand over at the counter"}
              </button>
            )}
            {hasNote && (
              <Link
                to="/warehouse/orders/$orderId/delivery-note"
                params={{ orderId: o.id }}
                className="btn btn-outline"
              >
                <FileText aria-hidden className="size-4" /> Delivery note
              </Link>
            )}
            <Link
              to="/sales/orders/$orderId/print"
              params={{ orderId: o.id }}
              className="btn btn-outline"
            >
              <Printer aria-hidden className="size-4" /> Print / PDF
            </Link>
            {seesInvoices && o.status !== "draft" && (
              <Link to="/finance/invoices" search={{ q: o.reference }} className="btn btn-outline">
                <ReceiptText aria-hidden className="size-4" /> Invoices
              </Link>
            )}
            <a
              href={whatsappLink(whatsappText(o, plain))}
              target="_blank"
              rel="noopener noreferrer"
              className="btn btn-outline"
            >
              <MessageCircle aria-hidden className="size-4" /> Share on WhatsApp
            </a>
          </div>
        </div>
        <Steps order={o} />
        {handOver.error && <ErrorNotice error={handOver.error} friendly={WAREHOUSE_ERROR} />}
        {stale && (
          <OrderStaleNotice onReload={onReload} error={error ?? cancel.error ?? undefined} />
        )}
        {error && !stale && <ErrorNotice error={error} friendly={ORDER_ERROR} />}
        {o.hold_expired && (
          <p role="status" className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
            {ORDER_ERROR.HOLD_EXPIRED}
          </p>
        )}
      </header>

      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <div className="flex min-w-0 flex-col gap-5">
          <Lines
            order={o}
            onCancelLine={
              !draft && o.status !== "cancelled" && mayWrite
                ? (line) => setCancelling({ line })
                : undefined
            }
          />
          <Activity order={o} />
        </div>
        <section aria-labelledby="facts-heading" className="glass flex flex-col gap-3 px-5 py-5">
          <h2 id="facts-heading" className="text-lg font-bold">
            Order facts
          </h2>
          <Facts
            rows={[
              [
                "Customer",
                <Link key="c" to="/customers/$customerId" params={{ customerId: o.customer_id }}>
                  {o.customer_name}
                </Link>,
              ],
              [
                "Channel",
                <span key="ch">
                  <ChannelLabel channel={o.channel} />
                  {o.source_reference ? ` · ${o.source_reference}` : ""}
                </span>,
              ],
              ["Selling branch", o.site.name],
              [
                o.fulfilment === "collect" ? "Collect" : "Deliver to",
                o.fulfilment === "collect"
                  ? `At ${o.site.name}`
                  : o.delivery
                    ? `${o.delivery.label} · ${o.delivery.address}`
                    : "—",
              ],
              [
                "Requested delivery",
                o.requested_delivery_on ? formatDate(o.requested_delivery_on) : "—",
              ],
              ["Created by", o.created_by_name],
              ...approvers(o),
              ...(waiting
                ? ([["Reserved until", holdTime(o.hold_expires_at)]] as Array<[string, string]>)
                : []),
              ...(o.cancel_reason
                ? ([["Cancelled because", o.cancel_reason]] as Array<[string, string]>)
                : []),
              ...(o.note ? ([["Note", o.note]] as Array<[string, string]>) : []),
            ]}
          />
        </section>
      </div>

      {cancelling && (
        <ReasonDialog
          title={
            cancelling.line
              ? `Cancel what is left of line ${cancelling.line.line_no}`
              : `${cancelLabel.replace("…", "")} ${o.reference}`
          }
          description={
            cancelling.line
              ? `${cancelling.line.sku_label}: ${openUnits(cancelling.line)} ${cancelling.line.unit_code} still open. Reserved stock goes back on the shelf.`
              : draft
                ? "The draft is kept, marked cancelled."
                : "Reserved stock goes back on the shelf and waiting lines stop waiting."
          }
          action={cancelling.line ? "Cancel the line" : "Cancel the order"}
          pending={cancel.isPending}
          error={cancel.error}
          onSubmit={doCancel}
          onClose={() => {
            cancel.reset();
            setCancelling(null);
          }}
        />
      )}
    </div>
  );
}

function approvers(o: SalesOrder): Array<[string, string]> {
  const names = [
    ...new Set(
      o.exceptions
        .filter((e) => e.status === "approved" && e.decided_by_name)
        .map((e) => e.decided_by_name!),
    ),
  ];
  return names.length ? [["Approved by", names.join(", ")]] : [];
}

/** Design O4's tracker: draft to delivered; the warehouse steps have no time on the order. */
function Steps({ order }: { order: SalesOrder }) {
  const list = steps(order);
  return (
    <ol aria-label="Order steps" className="flex flex-wrap gap-x-5 gap-y-2 text-sm">
      {list.map((s, i) => (
        <li
          key={s.label}
          aria-current={s.current ? "step" : undefined}
          className={clsx(
            "flex items-center gap-2",
            s.current ? "font-bold text-brand-700" : s.done ? "text-ink" : "text-ink-subtle",
          )}
        >
          <span
            aria-hidden
            className={clsx(
              "grid size-6 place-items-center rounded-full text-xs",
              s.done ? "bg-brand-600 text-white" : "border border-line",
            )}
          >
            {s.done ? <Check className="size-3.5" /> : i + 1}
          </span>
          {s.label}
          {s.at && <span className="text-xs font-normal text-ink-subtle">{stamp(s.at)}</span>}
        </li>
      ))}
    </ol>
  );
}

/** "AMX-2406 · exp 30 Jun 2027 · 10": the batches held for a line, in the line's unit. */
function batchText(l: OrderLine): string[] {
  return l.batches.map((b) => {
    const per = l.per_unit || 1;
    const qty =
      b.base_quantity % per === 0
        ? `${b.base_quantity / per}`
        : `${b.base_quantity} base unit${b.base_quantity === 1 ? "" : "s"}`;
    return `${b.lot_number} · exp ${formatDate(b.expires_on)} · ${qty}`;
  });
}

export function Lines({
  order: o,
  onCancelLine,
}: {
  order: SalesOrder;
  onCancelLine?: (line: OrderLine) => void;
}) {
  const draft = o.status === "draft";
  // Picked, dispatched and delivered columns once the warehouse has started on the order.
  const fulfilled = o.lines.some(
    (l) => l.picked_quantity + l.in_transit_quantity + l.delivered_quantity > 0,
  );
  return (
    <section aria-labelledby="lines-heading" className="glass min-w-0 px-5 py-5 sm:px-7">
      <h2 id="lines-heading" className="text-lg font-bold">
        Lines
      </h2>
      <div className="relative mt-3 overflow-x-auto rounded-control border border-line">
        <table className="w-full min-w-[56rem] border-collapse text-sm">
          <caption className="sr-only">The order's lines and their quantities</caption>
          <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
            <tr>
              <th scope="col" className="px-3 py-2">
                Line
              </th>
              <th scope="col" className="px-3 py-2">
                Price · source
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Ordered
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Reserved
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Backordered
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Cancelled
              </th>
              {fulfilled && (
                <>
                  <th scope="col" className="px-3 py-2 text-right">
                    Picked
                  </th>
                  <th scope="col" className="px-3 py-2 text-right">
                    Dispatched
                  </th>
                  <th scope="col" className="px-3 py-2 text-right">
                    Delivered
                  </th>
                </>
              )}
              <th scope="col" className="px-3 py-2">
                {fulfilled ? "Batches" : "Batches reserved"}
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Amount
              </th>
              {onCancelLine && (
                <th scope="col" className="px-3 py-2">
                  <span className="sr-only">Actions</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {o.lines.map((l) => {
              const pl = o.preview?.lines.find((x) => x.line_no === l.line_no);
              const price = draft ? pl?.unit_price : l.unit_price;
              const source = draft ? (l.override_price ? "override" : pl?.source) : l.price_source;
              const total = draft ? pl?.line_total : l.line_total;
              const batches = batchText(l);
              return (
                <tr key={l.line_no} data-testid="detail-line">
                  <td className="px-3 py-2.5">
                    {l.sku_label} · {l.unit_code}
                    <span className="block text-xs text-ink-subtle">{l.stock_code}</span>
                    {l.cancel_reason && (
                      <span className="block text-xs text-ink-subtle">
                        Cancelled: {l.cancel_reason}
                      </span>
                    )}
                  </td>
                  <td className="px-3 py-2.5 whitespace-nowrap">
                    {price ? formatKes(price) : "—"}
                    {source && (
                      <span className="block text-xs text-ink-subtle">
                        {PRICE_SOURCE_LABEL[source] ?? source}
                      </span>
                    )}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">
                    {l.quantity} {l.unit_code}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{l.reserved_quantity}</td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{l.backordered_quantity}</td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{l.cancelled_quantity}</td>
                  {fulfilled && (
                    <>
                      <td className="px-3 py-2.5 text-right tabular-nums">{l.picked_quantity}</td>
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {l.in_transit_quantity + l.delivered_quantity}
                      </td>
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {l.delivered_quantity}
                      </td>
                    </>
                  )}
                  <td className="px-3 py-2.5 text-xs">
                    {batches.length
                      ? batches.map((b) => (
                          <span key={b} className="block">
                            {b}
                          </span>
                        ))
                      : "—"}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">
                    {total ? formatKes(total) : "—"}
                  </td>
                  {onCancelLine && (
                    <td className="px-3 py-2.5 text-right">
                      {openUnits(l) > 0 && (
                        <button
                          type="button"
                          className="btn btn-ghost min-h-9 px-3 text-sm"
                          onClick={() => onCancelLine(l)}
                          aria-label={`Cancel the rest of line ${l.line_no}`}
                        >
                          Cancel…
                        </button>
                      )}
                    </td>
                  )}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="mt-2 text-xs text-ink-subtle">
        {draft
          ? "Edit is available in draft only. Prices are today's until the order is confirmed."
          : "A confirmed line is never edited: cancel what is left with a reason and make a new order if needed."}
      </p>
    </section>
  );
}

function Activity({ order }: { order: SalesOrder }) {
  const items = activity(order);
  return (
    <section aria-labelledby="activity-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="activity-heading" className="text-lg font-bold">
        Activity
      </h2>
      <ol className="mt-3 flex flex-col gap-3" data-testid="activity">
        {items.map((a, i) => (
          <li key={i} className="grid grid-cols-[6.5rem_minmax(0,1fr)] gap-3 text-sm">
            <time dateTime={a.at} className="text-ink-subtle tabular-nums">
              {stamp(a.at)}
            </time>
            <span>
              {a.text}
              {a.detail && <span className="block text-ink-subtle">“{a.detail}”</span>}
            </span>
          </li>
        ))}
      </ol>
    </section>
  );
}
