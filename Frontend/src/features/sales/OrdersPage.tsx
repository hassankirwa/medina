//! Sales orders (plan `sales-module-unified` phase 1; O1 restyled to the unified designs): every
//! channel's orders sold from the branches the user reads, newest first, in one full-width
//! table. Filters (search, status incl. "Awaiting approval", channel, selling branch, dates,
//! mine, backorders) live in the URL, so a view can be reloaded or shared. A row opens the order;
//! its ⋯ menu offers what the status and the user's rights allow (orderView `rowActions`).

import * as Menu from "@radix-ui/react-dropdown-menu";
import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import {
  Ban,
  Download,
  MapPin,
  Eye,
  Mail,
  MessageCircle,
  MoreHorizontal,
  Pencil,
  Phone,
  Plus,
  Search,
  ShieldCheck,
  type LucideIcon,
} from "lucide-react";
import { useState, type MouseEvent } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIsPhone } from "../../lib/useMediaQuery";
import { useCustomer } from "../customers/api";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { telesalesAccess } from "../telesales/telesales";
import { useSalesOrders, type SalesOrderSummary } from "./api";
import {
  CHANNELS,
  CHANNEL_LABEL,
  ORDER_ERROR,
  ORDER_STATUSES,
  STATUS_LABEL,
  salesAccess,
  stamp,
  whatsappLink,
  type OrdersSearch,
} from "./orders";
import {
  mailtoLink,
  orderLine,
  reachOf,
  ROW_ACTION_LABEL,
  rowActions,
  type RowAction,
  type RowRights,
} from "./orderView";
import { ChannelChip, OrderStatusPill } from "./parts";
import { SalesShell } from "./SalesShell";

const PAGE = 50;
const control =
  "min-h-11 min-w-0 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200";
const select = clsx(control, "flex-1 basis-36 sm:flex-none");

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
      q: search.q?.trim() || undefined,
      limit,
    },
    access.read,
  );
  const go = (next: OrdersSearch) => {
    setLimit(PAGE);
    void navigate({ to: "/sales/orders", search: { ...search, ...next }, replace: true });
  };
  // The API matches the search (order and customer code, name, customer PO, reference).
  const items = list.data?.items ?? [];
  const filtered = Object.values(search).some((v) => v !== undefined);
  const calls = telesalesAccess(me).any;
  const rights = (o: SalesOrderSummary): RowRights => ({
    create: access.create(o.site_id),
    confirm: access.confirm(o.site_id),
    calls,
  });

  return (
    <SalesShell tab="orders">
      <div className="space-y-5">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Sales orders</h1>
            <p className="mt-1">
              {search.status === "awaiting_approval"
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

        <section aria-labelledby="orders-heading" className="glass px-4 py-4 sm:px-6 sm:py-5">
          <h2 id="orders-heading" className="text-xl font-bold">
            Orders
            {list.data && (
              <span className="ml-1.5 font-semibold text-ink-subtle">({items.length})</span>
            )}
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
              {phone ? (
                <OrderCards items={items} rights={rights} />
              ) : (
                <OrderTable items={items} rights={rights} />
              )}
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
  q: undefined,
};

function Filters({ search, go }: { search: OrdersSearch; go: (s: OrdersSearch) => void }) {
  const me = useCurrentMe();
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  const [q, setQ] = useState(search.q ?? "");
  return (
    <form
      role="search"
      aria-label="Order filters"
      className="glass flex flex-wrap items-center gap-2.5 px-4 py-3 sm:px-5"
      onSubmit={(e) => {
        e.preventDefault();
        go({ q: q.trim() || undefined });
      }}
    >
      <label className="relative flex min-w-0 flex-[2_1_16rem]">
        <span className="sr-only">Search orders</span>
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-5 -translate-y-1/2 text-ink-subtle"
        />
        <input
          type="search"
          value={q}
          placeholder="Search order, customer or reference"
          onChange={(e) => {
            setQ(e.target.value);
            go({ q: e.target.value.trim() || undefined });
          }}
          className={clsx(control, "w-full pl-10")}
        />
      </label>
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

/** A click on the row opens the order, unless it was on a link, a button or the menu (whose
 *  portal's clicks bubble through React to the row), or the user was selecting text. */
function rowClick(e: MouseEvent<HTMLElement>, open: () => void) {
  const target = e.target as HTMLElement;
  if (!e.currentTarget.contains(target)) return;
  if (target.closest("a, button, input, select, [role='menu']")) return;
  if (window.getSelection()?.toString()) return;
  open();
}

type Rights = (o: SalesOrderSummary) => RowRights;

/** "4,340.00": the column says KES. */
const amount = (v: string | null | undefined) => (v ? formatKes(v).replace(/^KES\s*/, "") : "—");

function OrderTable({ items, rights }: { items: SalesOrderSummary[]; rights: Rights }) {
  const navigate = useNavigate();
  const th = "px-3 py-3 font-semibold";
  return (
    <div className="inset-card relative mt-3 overflow-x-auto">
      <table className="w-full min-w-[60rem] border-collapse text-sm">
        <caption className="sr-only">
          Orders, newest first. Open an order from its number; each row has an actions menu.
        </caption>
        <thead className="bg-brand-50/70 text-left text-ink">
          <tr>
            <th scope="col" className={th}>
              Order
            </th>
            <th scope="col" className={th}>
              Date
            </th>
            <th scope="col" className={th}>
              Customer
            </th>
            <th scope="col" className={th}>
              Channel
            </th>
            <th scope="col" className={th}>
              Salesperson
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Lines
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Excl. VAT (KES)
            </th>
            <th scope="col" className={th}>
              Status
            </th>
            <th scope="col" className={clsx(th, "w-12")}>
              <span className="sr-only">Actions</span>
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((o) => (
            <tr
              key={o.id}
              data-testid="order-row"
              className="cursor-pointer transition hover:bg-brand-50/50"
              onClick={(e) =>
                rowClick(
                  e,
                  () => void navigate({ to: "/sales/orders/$orderId", params: { orderId: o.id } }),
                )
              }
            >
              <td className="px-3 py-3 whitespace-nowrap">
                <Link
                  to="/sales/orders/$orderId"
                  params={{ orderId: o.id }}
                  className="font-bold text-ink hover:text-brand-700"
                >
                  {o.reference}
                </Link>
              </td>
              <td className="px-3 py-3 whitespace-nowrap tabular-nums">{stamp(o.created_at)}</td>
              <td className="px-3 py-3">
                <span className="font-semibold text-ink">{o.customer_name}</span>
                <span className="block text-xs text-ink-subtle">
                  {o.customer_code}
                  {o.source_reference ? ` · ${o.source_reference}` : ""}
                  {o.customer_po ? ` · PO ${o.customer_po}` : ""}
                </span>
              </td>
              <td className="px-3 py-3">
                <ChannelChip channel={o.channel} />
              </td>
              <td className="px-3 py-3">
                {o.salesperson_name ?? o.created_by_name}
                {o.salesperson_name && o.salesperson_name !== o.created_by_name && (
                  <span className="block text-xs text-ink-subtle">
                    Entered by {o.created_by_name}
                  </span>
                )}
              </td>
              <td className="px-3 py-3 text-right tabular-nums">{o.line_count}</td>
              <td className="px-3 py-3 text-right font-semibold whitespace-nowrap text-ink tabular-nums">
                {amount(o.total)}
              </td>
              <td className="px-3 py-3">
                <OrderStatusPill status={o.status} />
                {o.backordered_lines > 0 && (
                  <span className="mt-0.5 block text-xs font-semibold text-warning">
                    {o.backordered_lines} backordered
                  </span>
                )}
              </td>
              <td className="px-2 py-2 text-right">
                <RowMenu order={o} rights={rights(o)} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function OrderCards({ items, rights }: { items: SalesOrderSummary[]; rights: Rights }) {
  return (
    <ul aria-label="Orders, newest first" className="mt-3 divide-y divide-line">
      {items.map((o) => (
        <li key={o.id} data-testid="order-card" className="py-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <Link
                to="/sales/orders/$orderId"
                params={{ orderId: o.id }}
                className="font-bold text-ink"
              >
                {o.reference}
              </Link>
              <p className="text-sm">{o.customer_name}</p>
              <p className="mt-1 flex flex-wrap items-center gap-2 text-sm text-ink-subtle">
                <ChannelChip channel={o.channel} /> {stamp(o.created_at)}
              </p>
            </div>
            <div className="flex shrink-0 items-start gap-1">
              <div className="flex flex-col items-end gap-1">
                <OrderStatusPill status={o.status} />
                <span className="text-sm font-semibold tabular-nums">
                  {o.total ? `${formatKes(o.total)} excl. VAT` : "—"}
                </span>
              </div>
              <RowMenu order={o} rights={rights(o)} />
            </div>
          </div>
        </li>
      ))}
    </ul>
  );
}

const ACTION_ICON: Record<RowAction, LucideIcon> = {
  view: Eye,
  call: Phone,
  email: Mail,
  whatsapp: MessageCircle,
  edit: Pencil,
  review: ShieldCheck,
  delivery: MapPin,
  summary: Download,
  cancel: Ban,
};

const itemClass =
  "flex min-h-11 cursor-pointer items-center gap-3 rounded-xl px-3 font-semibold outline-none";
const itemTone = (a: RowAction) =>
  a === "cancel"
    ? "text-danger data-[highlighted]:bg-danger-50"
    : "text-ink data-[highlighted]:bg-brand-50 data-[highlighted]:text-brand-700";

/** The row's ⋯ menu (Radix: arrow keys move, Escape closes and focus returns to ⋯). */
function RowMenu({ order: o, rights }: { order: SalesOrderSummary; rights: RowRights }) {
  return (
    <Menu.Root modal={false}>
      <Menu.Trigger
        aria-label={`Actions for ${o.reference}`}
        className="inline-grid size-10 place-items-center rounded-full text-ink-muted transition hover:bg-brand-50 hover:text-brand-700 data-[state=open]:bg-brand-50 data-[state=open]:text-brand-700"
      >
        <MoreHorizontal aria-hidden className="size-5" />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content
          align="end"
          sideOffset={6}
          aria-label={`${o.reference} actions`}
          className="z-50 w-64 rounded-2xl border border-line bg-white p-1.5 shadow-card"
        >
          <RowMenuItems order={o} rights={rights} />
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}

/** Mounted only while the menu is open: the customer's contacts load then. */
function RowMenuItems({ order: o, rights }: { order: SalesOrderSummary; rights: RowRights }) {
  const customer = useCustomer(o.customer_id);
  const reach = customer.data ? reachOf(customer.data.contacts) : undefined;
  const actions = rowActions(o, rights, reach);
  const params = { orderId: o.id };
  const render = (a: RowAction) => {
    const Icon = ACTION_ICON[a];
    const label = (
      <>
        <Icon aria-hidden className="size-4 shrink-0" />
        {ROW_ACTION_LABEL[a]}
      </>
    );
    switch (a) {
      case "view":
        return (
          <Link to="/sales/orders/$orderId" params={params}>
            {label}
          </Link>
        );
      case "call":
        return (
          <Link to="/telesales" search={{ customer: o.customer_id, order: o.id }}>
            {label}
          </Link>
        );
      case "email":
        return <a href={mailtoLink(reach?.email ?? "", o)}>{label}</a>;
      case "whatsapp":
        return (
          <a
            href={whatsappLink(orderLine(o), reach?.phone)}
            target="_blank"
            rel="noopener noreferrer"
          >
            {label}
          </a>
        );
      case "edit":
        return (
          <Link to="/sales/orders/$orderId/edit" params={params}>
            {label}
          </Link>
        );
      case "review":
        return (
          <Link to="/sales/orders/$orderId/review" params={params}>
            {label}
          </Link>
        );
      case "delivery":
        return (
          <Link to="/sales/orders/$orderId" params={params} search={{ delivery: true }}>
            {label}
          </Link>
        );
      case "summary":
        return (
          <Link to="/sales/orders/$orderId/print" params={params}>
            {label}
          </Link>
        );
      case "cancel":
        return (
          <Link to="/sales/orders/$orderId" params={params} search={{ cancel: true }}>
            {label}
          </Link>
        );
    }
  };
  return (
    <>
      {actions.map((a) => (
        <Menu.Item key={a} asChild className={clsx(itemClass, itemTone(a))}>
          {render(a)}
        </Menu.Item>
      ))}
      {customer.isPending && (
        <p role="status" className="px-3 py-2 text-xs text-ink-subtle">
          Loading the customer&apos;s contacts…
        </p>
      )}
    </>
  );
}
