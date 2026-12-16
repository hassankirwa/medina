//! The customer page's Orders tab (design S2b): this customer's orders, newest first, with a
//! status filter, and a link to the full list filtered to the customer.

import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useSalesOrders, type OrderStatus } from "./api";
import { ORDER_ERROR, ORDER_STATUSES, STATUS_LABEL } from "./orders";
import { ChannelLabel, OrderStatusPill } from "./parts";

export function CustomerOrders({ customerId }: { customerId: string }) {
  const [status, setStatus] = useState<OrderStatus | "">("");
  const list = useSalesOrders({ customer_id: customerId, status: status || undefined, limit: 50 });
  const items = list.data?.items ?? [];
  return (
    <section aria-labelledby="customer-orders-heading" className="glass px-5 py-5 sm:px-7">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 id="customer-orders-heading" className="text-lg font-bold">
          Orders
        </h2>
        <div className="flex flex-wrap items-center gap-2">
          <select
            aria-label="Order status"
            value={status}
            onChange={(e) => setStatus(e.target.value as OrderStatus | "")}
            className="min-h-11 rounded-control border border-line bg-white px-3 font-medium"
          >
            <option value="">All statuses</option>
            {ORDER_STATUSES.map((s) => (
              <option key={s} value={s}>
                {STATUS_LABEL[s]}
              </option>
            ))}
          </select>
          <Link to="/sales/orders" search={{ customer: customerId }} className="btn btn-ghost px-3">
            Open in Sales orders
          </Link>
        </div>
      </div>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} className="mt-3" friendly={ORDER_ERROR} />
      ) : items.length === 0 ? (
        <p className="mt-3">{status ? "No orders with this status." : "No orders yet."}</p>
      ) : (
        <div className="mt-3 overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[40rem] border-collapse text-sm">
            <caption className="sr-only">This customer's orders, newest first</caption>
            <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
              <tr>
                <th scope="col" className="px-3 py-2">
                  Order
                </th>
                <th scope="col" className="px-3 py-2">
                  Date
                </th>
                <th scope="col" className="px-3 py-2">
                  Channel
                </th>
                <th scope="col" className="px-3 py-2">
                  Branch
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Total excl. VAT
                </th>
                <th scope="col" className="px-3 py-2">
                  Status
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {items.map((o) => (
                <tr key={o.id} data-testid="customer-order">
                  <td className="px-3 py-2.5">
                    <Link
                      to="/sales/orders/$orderId"
                      params={{ orderId: o.id }}
                      className="font-semibold"
                    >
                      {o.reference}
                    </Link>
                  </td>
                  <td className="px-3 py-2.5 whitespace-nowrap">{formatDate(o.created_at)}</td>
                  <td className="px-3 py-2.5">
                    <ChannelLabel channel={o.channel} />
                  </td>
                  <td className="px-3 py-2.5">{o.site_name}</td>
                  <td className="px-3 py-2.5 text-right tabular-nums">
                    {o.total ? formatKes(o.total) : "—"}
                  </td>
                  <td className="px-3 py-2.5">
                    <OrderStatusPill status={o.status} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
