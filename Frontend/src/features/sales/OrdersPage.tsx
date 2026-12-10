//! Orders list (design O1, phone O1p): orders sold from the branches the user reads, newest
//! first. Filters for status, channel, selling branch, "mine" and a date range live in the URL,
//! so a view can be reloaded or shared; "Awaiting approval" is this list filtered by status.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Plus, ShoppingBag } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIsPhone } from "../../lib/useMediaQuery";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useSalesOrders, type SalesOrderSummary } from "./api";
import {
  CHANNELS,
  CHANNEL_LABEL,
  holdTime,
  ORDER_ERROR,
  ORDER_STATUSES,
  STATUS_LABEL,
  salesAccess,
  type OrdersSearch,
} from "./orders";
import { ChannelLabel, OrderStatusPill } from "./parts";
import { SalesShell } from "./SalesShell";

const PAGE = 50;
const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function OrdersPage(search: OrdersSearch) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const navigate = useNavigate();
  const phone = useIsPhone();
  const [limit, setLimit] = useState(PAGE);
  const list = useSalesOrders(
    {
      status: search.status,
      channel: search.channel,
      site_id: search.branch,
      customer_id: search.customer,
      mine: search.mine,
      from: search.from,
      to: search.to,
      backordered: search.backordered,
      limit,
    },
    access.read,
  );
  const go = (next: OrdersSearch) => {
    setLimit(PAGE);
    void navigate({ to: "/sales/orders", search: { ...search, ...next }, replace: true });
  };
  const items = list.data?.items ?? [];
  const filtered = Object.values(search).some((v) => v !== undefined);
  const approval = search.status === "awaiting_approval";

  return (
    <SalesShell tab={approval ? "approval" : "orders"}>
      <div className="mx-auto max-w-6xl space-y-5">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              {approval ? "Awaiting approval" : "Sales orders"}
            </h1>
            <p className="mt-1">
              {approval
                ? "Orders holding stock while a price, credit or licence exception waits for a decision."
                : "One workflow for every channel: phone, WhatsApp, email and walk-in."}
            </p>
          </div>
          {access.createSites.length > 0 && (
            <div className="flex flex-wrap gap-2">
              <Link
                to="/sales/orders/new"
                search={{ channel: "walk_in" }}
                className="btn btn-outline"
              >
                Walk-in sale
              </Link>
              <Link to="/sales/orders/new" className="btn btn-primary">
                <Plus aria-hidden className="size-4" /> New order
              </Link>
            </div>
          )}
        </header>

        <Filters search={search} go={go} />

        <section aria-labelledby="orders-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="orders-heading" className="flex items-center gap-2 text-xl font-bold">
            <ShoppingBag aria-hidden className="size-5 text-brand-600" /> Orders
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={ORDER_ERROR} />
          ) : items.length === 0 ? (
            <div className="mt-3 space-y-2">
              <p>{filtered ? "No orders match these filters." : "No orders yet."}</p>
              {filtered && (
                <button type="button" className="btn btn-outline" onClick={() => go(CLEAR)}>
                  Clear filters
                </button>
              )}
            </div>
          ) : (
            <>
              {phone ? <OrderCards items={items} /> : <OrderTable items={items} />}
              <p className="mt-3 text-sm text-ink-subtle">
                {items.length} {items.length === 1 ? "order" : "orders"} shown · filters are kept in
                the page address, so a filtered list can be shared
              </p>
              {list.data?.next_before != null && limit < 200 && (
                <button
                  type="button"
                  className="btn btn-outline mt-3 w-full sm:w-auto"
                  disabled={list.isFetching}
                  onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
                >
                  {list.isFetching ? "Loading…" : "Show more"}
                </button>
              )}
            </>
          )}
        </section>
      </div>
    </SalesShell>
  );
}

const CLEAR: OrdersSearch = {
  status: undefined,
  channel: undefined,
  branch: undefined,
  customer: undefined,
  mine: undefined,
  from: undefined,
  to: undefined,
  backordered: undefined,
};

function Filters({ search, go }: { search: OrdersSearch; go: (s: OrdersSearch) => void }) {
  const me = useCurrentMe();
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  return (
    <form
      role="search"
      aria-label="Order filters"
      className="flex flex-wrap items-center gap-2.5"
      onSubmit={(e) => e.preventDefault()}
    >
      <select
        aria-label="Status"
        className={select}
        value={search.status ?? ""}
        onChange={(e) => go({ status: (e.target.value || undefined) as OrdersSearch["status"] })}
      >
        <option value="">All statuses</option>
        {ORDER_STATUSES.map((s) => (
          <option key={s} value={s}>
            {STATUS_LABEL[s]}
          </option>
        ))}
      </select>
      <select
        aria-label="Channel"
        className={select}
        value={search.channel ?? ""}
        onChange={(e) => go({ channel: (e.target.value || undefined) as OrdersSearch["channel"] })}
      >
        <option value="">All channels</option>
        {CHANNELS.map((c) => (
          <option key={c} value={c}>
            {CHANNEL_LABEL[c]}
          </option>
        ))}
      </select>
      {branches.length > 1 && (
        <select
          aria-label="Selling branch"
          className={select}
          value={search.branch ?? ""}
          onChange={(e) => go({ branch: e.target.value || undefined })}
        >
          <option value="">All branches</option>
          {branches.map((b) => (
            <option key={b.id} value={b.id}>
              {b.name}
            </option>
          ))}
        </select>
      )}
      <label className="flex min-h-11 items-center gap-2 text-sm font-semibold">
        From
        <input
          type="date"
          aria-label="Created from"
          className={clsx(select, "basis-40")}
          value={search.from ?? ""}
          onChange={(e) => go({ from: e.target.value || undefined })}
        />
      </label>
      <label className="flex min-h-11 items-center gap-2 text-sm font-semibold">
        To
        <input
          type="date"
          aria-label="Created to"
          className={clsx(select, "basis-40")}
          value={search.to ?? ""}
          onChange={(e) => go({ to: e.target.value || undefined })}
        />
      </label>
      <label className="flex min-h-11 items-center gap-2 font-semibold">
        <input
          type="checkbox"
          className="size-4 accent-brand-600"
          checked={!!search.mine}
          onChange={(e) => go({ mine: e.target.checked || undefined })}
        />
        Mine
      </label>
      <label className="flex min-h-11 items-center gap-2 font-semibold">
        <input
          type="checkbox"
          className="size-4 accent-brand-600"
          checked={!!search.backordered}
          onChange={(e) => go({ backordered: e.target.checked || undefined })}
        />
        With backorders
      </label>
    </form>
  );
}

const delivery = (o: SalesOrderSummary) =>
  o.requested_delivery_on ? formatDate(o.requested_delivery_on) : "—";

function OrderTable({ items }: { items: SalesOrderSummary[] }) {
  const th = "px-3 py-2";
  return (
    <div className="mt-3 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[60rem] border-collapse text-sm">
        <caption className="sr-only">Orders, newest first</caption>
        <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
          <tr>
            <th scope="col" className={th}>
              Order
            </th>
            <th scope="col" className={th}>
              Customer
            </th>
            <th scope="col" className={th}>
              Channel
            </th>
            <th scope="col" className={th}>
              Selling branch
            </th>
            <th scope="col" className={th}>
              Created by
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Total
            </th>
            <th scope="col" className={th}>
              Status
            </th>
            <th scope="col" className={th}>
              Reserved until
            </th>
            <th scope="col" className={th}>
              Delivery
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((o) => (
            <tr key={o.id} data-testid="order-row" className="hover:bg-brand-50/40">
              <td className="px-3 py-2.5 whitespace-nowrap">
                <Link
                  to="/sales/orders/$orderId"
                  params={{ orderId: o.id }}
                  className="font-semibold"
                >
                  {o.reference}
                </Link>
              </td>
              <td className="px-3 py-2.5">
                {o.customer_name}
                <span className="block text-xs text-ink-subtle">{o.customer_code}</span>
              </td>
              <td className="px-3 py-2.5">
                <ChannelLabel channel={o.channel} />
              </td>
              <td className="px-3 py-2.5">{o.site_name}</td>
              <td className="px-3 py-2.5">{o.created_by_name}</td>
              <td className="px-3 py-2.5 text-right whitespace-nowrap tabular-nums">
                {o.total ? formatKes(o.total) : "—"}
              </td>
              <td className="px-3 py-2.5">
                <OrderStatusPill status={o.status} />
                {o.backordered_lines > 0 && (
                  <span className="mt-0.5 block text-xs font-semibold text-warning">
                    {o.backordered_lines} backordered
                  </span>
                )}
              </td>
              <td className="px-3 py-2.5 tabular-nums">{holdTime(o.hold_expires_at)}</td>
              <td className="px-3 py-2.5 whitespace-nowrap">{delivery(o)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function OrderCards({ items }: { items: SalesOrderSummary[] }) {
  return (
    <ul aria-label="Orders, newest first" className="mt-3 divide-y divide-line">
      {items.map((o) => (
        <li key={o.id} data-testid="order-card" className="py-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <Link
                to="/sales/orders/$orderId"
                params={{ orderId: o.id }}
                className="font-semibold"
              >
                {o.reference}
              </Link>
              <p className="text-sm">{o.customer_name}</p>
              <p className="text-sm text-ink-subtle">
                {CHANNEL_LABEL[o.channel]} · {o.site_name}
              </p>
            </div>
            <div className="flex shrink-0 flex-col items-end gap-1">
              <OrderStatusPill status={o.status} />
              <span className="text-sm font-semibold tabular-nums">
                {o.total ? formatKes(o.total) : "—"}
              </span>
            </div>
          </div>
          {o.hold_expires_at && (
            <p className="mt-1 text-xs text-warning">
              Stock held until {holdTime(o.hold_expires_at)}
            </p>
          )}
        </li>
      ))}
    </ul>
  );
}
