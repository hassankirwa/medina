//! Order detail (design O4): the order's status and facts, and each line's quantities (ordered,
//! reserved, backordered, cancelled) with its frozen price and source.

import { Link } from "@tanstack/react-router";
import { Pencil } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Facts, Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useSalesOrder, type SalesOrder } from "./api";
import { holdTime, ORDER_ERROR, PRICE_SOURCE_LABEL, salesAccess } from "./orders";
import { ChannelLabel, OrderStatusPill } from "./parts";
import { SalesShell } from "./SalesShell";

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
        <OrderView order={order.data} />
      )}
    </SalesShell>
  );
}

function OrderView({ order: o }: { order: SalesOrder }) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const draft = o.status === "draft";
  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5">
      <header className="glass flex flex-col gap-3 px-5 py-5 sm:px-7 lg:flex-row lg:items-start lg:justify-between">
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
            <>
              <Link
                to="/sales/orders/$orderId/edit"
                params={{ orderId: o.id }}
                className="btn btn-outline"
              >
                <Pencil aria-hidden className="size-4" /> Edit
              </Link>
              <Link
                to="/sales/orders/$orderId/review"
                params={{ orderId: o.id }}
                className="btn btn-primary"
              >
                Review &amp; confirm
              </Link>
            </>
          )}
        </div>
      </header>

      <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <Lines order={o} />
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
              ...(o.status === "awaiting_approval"
                ? ([["Reserved until", holdTime(o.hold_expires_at)]] as Array<[string, string]>)
                : []),
              ...(o.note ? ([["Note", o.note]] as Array<[string, string]>) : []),
            ]}
          />
        </section>
      </div>
    </div>
  );
}

export function Lines({ order: o }: { order: SalesOrder }) {
  const draft = o.status === "draft";
  return (
    <section aria-labelledby="lines-heading" className="glass min-w-0 px-5 py-5 sm:px-7">
      <h2 id="lines-heading" className="text-lg font-bold">
        Lines
      </h2>
      <div className="mt-3 overflow-x-auto rounded-control border border-line">
        <table className="w-full min-w-[48rem] border-collapse text-sm">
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
              <th scope="col" className="px-3 py-2 text-right">
                Amount
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {o.lines.map((l) => {
              const pl = o.preview?.lines.find((x) => x.line_no === l.line_no);
              const price = draft ? pl?.unit_price : l.unit_price;
              const source = draft ? (l.override_price ? "override" : pl?.source) : l.price_source;
              const total = draft ? pl?.line_total : l.line_total;
              return (
                <tr key={l.line_no} data-testid="detail-line">
                  <td className="px-3 py-2.5">
                    {l.sku_label} · {l.unit_code}
                    <span className="block text-xs text-ink-subtle">{l.stock_code}</span>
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
                  <td className="px-3 py-2.5 text-right tabular-nums">
                    {total ? formatKes(total) : "—"}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {!draft && (
        <p className="mt-2 text-xs text-ink-subtle">
          A confirmed line is never edited: cancel what is left with a reason and make a new order
          if needed.
        </p>
      )}
    </section>
  );
}
