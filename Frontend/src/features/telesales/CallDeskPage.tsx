//! My call desk (design U1; T1 before it): the agent's customer callbacks in one table (time,
//! customer, contact, phone, reason, status) with search, a day filter (today, tomorrow, this
//! week) and a type filter (pending, scheduled), "Schedule callback", and "Log incoming call",
//! which opens the incoming-call popup (simulated, BD-15). A row's Call starts the callback and
//! opens the callback order (U3). Starting any other call ("Start a call", also opened by
//! "Call customer" on an order), the call in progress, recent calls and the agent's open orders
//! stay below.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import {
  CalendarDays,
  Phone,
  PhoneIncoming,
  PhoneOutgoing,
  Plus,
  Search,
  type LucideIcon,
} from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { TextField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCustomer, useCustomers, type CustomerSummary } from "../customers/api";
import { CustomerChip } from "../customers/CustomerChip";
import { CustomerPicker } from "../customers/CustomerPicker";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { useSalesOrder, useSalesOrders } from "../sales/api";
import { displayPhone } from "../sales/orderEntry";
import { salesAccess } from "../sales/orders";
import { reachOf } from "../sales/orderView";
import { OrderStatusPill } from "../sales/parts";
import { useCallbacks, useDesk, useStartCall, type CallDirection, type CallRecord } from "./api";
import { ScheduleCallbackDialog } from "./CallbackDialogs";
import { deskRows, type DeskDay, type DeskKind, type DeskRow, type DeskState } from "./desk";
import { IncomingCallDialog } from "./IncomingCallDialog";
import { CallDirectionIcon, OutcomeLabel } from "./parts";
import { CALL_ERROR, formatTime, telesalesAccess, type TelesalesAccess } from "./telesales";
import { TelesalesShell } from "./TelesalesShell";

export function CallDeskPage({ customer, order }: { customer?: string; order?: string }) {
  const me = useCurrentMe();
  const access = telesalesAccess(me);
  const site = access.sites[0]?.id ?? "";
  const desk = useDesk(site || undefined);
  const [starting, setStarting] = useState(!!customer);
  const [incoming, setIncoming] = useState(false);
  const [scheduling, setScheduling] = useState(false);
  const onCall = !!desk.data?.open_call;
  const numbers = [
    ...new Set((desk.data?.recent_calls ?? []).map((c) => c.phone).filter((p): p is string => !!p)),
  ];
  return (
    <TelesalesShell tab="desk">
      <div className="flex flex-col gap-5">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-3xl font-extrabold tracking-tight sm:text-4xl">My call desk</h1>
            <p className="mt-1 text-lg">Manage customer calls and callbacks</p>
          </div>
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              className="btn btn-outline"
              aria-expanded={starting}
              aria-controls="start-call"
              onClick={() => setStarting((s) => !s)}
            >
              <PhoneOutgoing aria-hidden className="size-5" /> Start a call
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={onCall || !site}
              title={onCall ? "End your current call first" : undefined}
              onClick={() => setIncoming(true)}
            >
              <PhoneIncoming aria-hidden className="size-5" /> Log incoming call
            </button>
          </div>
        </header>

        {desk.data?.open_call && <OnCallNotice call={desk.data.open_call} />}
        {starting && <StartCall access={access} prefillId={customer} orderId={order} />}

        {desk.isPending ? (
          <Loading />
        ) : desk.error ? (
          <ErrorNotice error={desk.error} />
        ) : (
          <>
            <CallbacksTable onCall={onCall} onSchedule={() => setScheduling(true)} />
            <Secondary recent={desk.data.recent_calls} />
          </>
        )}
      </div>
      {incoming && site && (
        <IncomingCallDialog siteId={site} numbers={numbers} onClose={() => setIncoming(false)} />
      )}
      {scheduling && site && (
        <ScheduleCallbackDialog open onOpenChange={setScheduling} siteId={site} />
      )}
    </TelesalesShell>
  );
}

function OnCallNotice({ call: c }: { call: CallRecord }) {
  return (
    <div
      role="status"
      className="flex flex-wrap items-center justify-between gap-3 rounded-panel border border-success/20 bg-success-50/90 px-5 py-3 shadow-panel"
    >
      <p className="font-semibold">
        You are on {c.reference} with {c.customer_name}.
      </p>
      <Link to="/telesales/calls/$callId" params={{ callId: c.id }} className="btn btn-primary">
        Return to call
      </Link>
    </div>
  );
}

const control =
  "min-h-12 min-w-0 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200";

const STATE: Record<DeskState, { label: string; tone: string }> = {
  overdue: { label: "Overdue", tone: "bg-danger-50 text-danger" },
  due: { label: "Pending", tone: "bg-brand-100/80 text-brand-700" },
  scheduled: { label: "Scheduled", tone: "bg-brand-50 text-brand-700" },
  in_progress: { label: "In progress", tone: "bg-success-50 text-success" },
};

function CallbacksTable({ onCall, onSchedule }: { onCall: boolean; onSchedule: () => void }) {
  const callbacks = useCallbacks({ mine: true, state: "open", limit: 200 });
  const [q, setQ] = useState("");
  const [day, setDay] = useState<DeskDay>("today");
  const [kind, setKind] = useState<DeskKind>("all");
  // A number typed in the search finds the customers with that phone.
  const digits = q.replace(/\D/g, "");
  const byPhone = useCustomers({ q: digits.length >= 4 ? q.trim() : undefined, limit: 50 });
  const phoneIds = digits.length >= 4 ? (byPhone.data?.items ?? []).map((c) => c.id) : undefined;
  const rows = deskRows(callbacks.data ?? [], { q, day, kind, customerIds: phoneIds });
  const overdue = rows.filter((r) => r.state === "overdue").length;
  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <label className="relative flex min-w-0 flex-[3_1_18rem]">
          <span className="sr-only">Search callbacks</span>
          <Search
            aria-hidden
            className="pointer-events-none absolute top-1/2 left-4 size-5 -translate-y-1/2 text-ink-subtle"
          />
          <input
            type="search"
            value={q}
            placeholder="Search customer, phone or reference"
            onChange={(e) => setQ(e.target.value)}
            className={clsx(control, "w-full pl-12")}
          />
        </label>
        <label className="relative flex flex-[1_1_10rem]">
          <CalendarDays
            aria-hidden
            className="pointer-events-none absolute top-1/2 left-3 size-5 -translate-y-1/2 text-ink-muted"
          />
          <select
            aria-label="Day"
            className={clsx(control, "w-full pl-10")}
            value={day}
            onChange={(e) => setDay(e.target.value as DeskDay)}
          >
            <option value="today">Today</option>
            <option value="tomorrow">Tomorrow</option>
            <option value="week">This week</option>
          </select>
        </label>
        <select
          aria-label="Callback type"
          className={clsx(control, "flex-[1_1_10rem]")}
          value={kind}
          onChange={(e) => setKind(e.target.value as DeskKind)}
        >
          <option value="all">All callbacks</option>
          <option value="pending">Pending</option>
          <option value="scheduled">Scheduled</option>
        </select>
        <button type="button" className="btn btn-primary min-h-12" onClick={onSchedule}>
          <Plus aria-hidden className="size-5" /> Schedule callback
        </button>
      </div>

      <section aria-labelledby="callbacks-heading" className="glass px-4 py-4 sm:px-6 sm:py-5">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <h2 id="callbacks-heading" className="text-2xl font-bold">
            Customer callbacks <span className="font-semibold text-ink-muted">({rows.length})</span>
          </h2>
          {overdue > 0 && <p className="text-sm font-semibold text-danger">{overdue} overdue</p>}
        </div>
        {callbacks.isPending ? (
          <Loading />
        ) : callbacks.error ? (
          <ErrorNotice error={callbacks.error} className="mt-3" />
        ) : rows.length === 0 ? (
          <p className="mt-3">No callbacks {day === "today" ? "today" : "for these filters"}.</p>
        ) : (
          <div className="inset-card relative mt-3 overflow-x-auto">
            <table className="w-full min-w-[56rem] border-collapse text-[0.95rem]">
              <caption className="sr-only">Your open callbacks, soonest first</caption>
              <thead className="bg-brand-50/70 text-left text-ink-muted">
                <tr>
                  {["Time (EAT)", "Customer", "Contact", "Phone", "Reason", "Status"].map((h) => (
                    <th key={h} scope="col" className="px-4 py-3 font-semibold">
                      {h}
                    </th>
                  ))}
                  <th scope="col" className="w-28 px-4 py-3">
                    <span className="sr-only">Call</span>
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {rows.map((r) => (
                  <CallbackRow key={r.callback.id} row={r} disabled={onCall} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </>
  );
}

function CallbackRow({ row, disabled }: { row: DeskRow; disabled: boolean }) {
  const { callback: c, state } = row;
  const me = useCurrentMe();
  const sales = salesAccess(me);
  const navigate = useNavigate();
  const customer = useCustomer(c.customer_id);
  const reach = customer.data ? reachOf(customer.data.contacts) : null;
  const start = useStartCall();
  const idem = useIdempotencyKey();
  const urgent = state === "overdue" || state === "due";
  return (
    <tr data-testid="desk-callback" className="align-middle">
      <td className="px-4 py-3 whitespace-nowrap tabular-nums">{row.time}</td>
      <td className="px-4 py-3 font-medium text-ink">{c.customer_name}</td>
      <td className="px-4 py-3">{reach?.name ?? "—"}</td>
      <td className="px-4 py-3 whitespace-nowrap tabular-nums">
        {reach?.phone ? displayPhone(reach.phone) : "—"}
      </td>
      <td className="px-4 py-3">{c.reason}</td>
      <td className="px-4 py-3">
        <span className={clsx("chip px-3 py-1 text-sm", STATE[state].tone)}>
          {STATE[state].label}
        </span>
      </td>
      <td className="px-3 py-2 text-right">
        <button
          type="button"
          className={clsx(
            "btn min-h-10 px-3 text-sm whitespace-nowrap",
            urgent ? "btn-primary" : "btn-outline",
          )}
          disabled={disabled || start.isPending || state === "in_progress"}
          title={disabled ? "End your current call first" : undefined}
          onClick={() =>
            start.mutate(
              {
                key: idem.key(),
                body: {
                  site_id: c.site_id,
                  customer_id: c.customer_id,
                  direction: "outbound",
                  callback_id: c.id,
                  ...(reach?.phone ? { phone: reach.phone } : {}),
                },
              },
              {
                onSuccess: (call) =>
                  void navigate(
                    sales.create(c.site_id)
                      ? {
                          to: "/sales/orders/new",
                          search: { channel: "phone", customer: c.customer_id, call: call.id },
                        }
                      : { to: "/telesales/calls/$callId", params: { callId: call.id } },
                  ),
                onError: () => idem.renew(),
              },
            )
          }
        >
          <Phone aria-hidden className="size-4" /> {urgent ? "Call now" : "Call"}
        </button>
        {start.error && (
          <ErrorNotice error={start.error} friendly={CALL_ERROR} className="mt-1 text-left" />
        )}
      </td>
    </tr>
  );
}

function StartCall({
  access,
  prefillId,
  orderId,
}: {
  access: TelesalesAccess;
  prefillId?: string;
  /** "Call customer" on an order: the call opens that order. */
  orderId?: string;
}) {
  const navigate = useNavigate();
  const prefill = useCustomer(prefillId ?? "");
  const order = useSalesOrder(orderId ?? "");
  const [picked, setPicked] = useState<CustomerSummary | null>(null);
  const [direction, setDirection] = useState<CallDirection>(prefillId ? "outbound" : "inbound");
  const [typed, setTyped] = useState<string | null>(null);
  const [error, setError] = useState<string>();
  const [site, setSite] = useState(access.sites[0]?.id ?? "");
  const start = useStartCall();
  const idem = useIdempotencyKey();
  const customer =
    picked ??
    (prefill.data
      ? {
          id: prefill.data.id,
          code: prefill.data.code,
          name: prefill.data.name,
          status: prefill.data.status,
        }
      : null);
  // Calling an order's customer: their number is filled in.
  const phone =
    typed ?? (!picked && prefill.data ? (reachOf(prefill.data.contacts).phone ?? "") : "");
  const withOrder =
    orderId && order.data && order.data.customer_id === customer?.id ? order.data : null;
  return (
    <section
      id="start-call"
      aria-labelledby="start-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="start-heading" className="text-lg font-bold">
        Start a call
        {withOrder && (
          <span className="ml-2 text-base font-semibold text-ink-muted">
            about {withOrder.reference}
          </span>
        )}
      </h2>
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          if (!customer)
            return setError("Find the customer first. A new caller is added as a customer.");
          setError(undefined);
          start.mutate(
            {
              key: idem.key(),
              body: {
                site_id: site,
                customer_id: customer.id,
                direction,
                ...(phone.trim() ? { phone: phone.trim() } : {}),
              },
            },
            {
              onSuccess: (c) => {
                idem.renew();
                if (withOrder)
                  void navigate(
                    withOrder.status === "draft"
                      ? {
                          to: "/sales/orders/$orderId/edit",
                          params: { orderId: withOrder.id },
                          search: { call: c.id },
                        }
                      : { to: "/sales/orders/$orderId", params: { orderId: withOrder.id } },
                  );
                else void navigate({ to: "/telesales/calls/$callId", params: { callId: c.id } });
              },
              onError: (err) => {
                if (err.status >= 400 && err.status < 500) idem.renew();
              },
            },
          );
        }}
      >
        <div className="grid gap-4 md:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
          {customer ? (
            <div className="flex flex-col gap-1.5">
              <span className="text-sm font-semibold text-ink">Customer</span>
              <div className="flex min-h-11 flex-wrap items-center gap-3">
                <CustomerChip customer={customer} link={false} />
                <button
                  type="button"
                  className="btn btn-ghost px-3"
                  onClick={() => {
                    setPicked(null);
                    setTyped(null);
                    if (prefillId) void navigate({ to: "/telesales", search: {} });
                  }}
                >
                  Change
                </button>
              </div>
            </div>
          ) : (
            <CustomerPicker
              value={null}
              error={error}
              hint="Name, code, phone number or a contact's name."
              onChange={(c) => c && setPicked(c)}
            />
          )}
          <TextField label="Phone number (optional)" value={phone} onChange={setTyped} />
        </div>
        <div className="flex flex-wrap items-end justify-between gap-3">
          <fieldset className="flex flex-wrap gap-2">
            <legend className="mb-1.5 text-sm font-semibold text-ink">Direction</legend>
            {(["inbound", "outbound"] as const).map((d) => {
              const Icon: LucideIcon = d === "inbound" ? PhoneIncoming : PhoneOutgoing;
              return (
                <label
                  key={d}
                  className={clsx(
                    "inline-flex min-h-11 cursor-pointer items-center gap-2 rounded-control border px-3 font-semibold",
                    direction === d
                      ? "border-brand-500 bg-brand-50 text-brand-700"
                      : "border-line bg-white",
                  )}
                >
                  <input
                    type="radio"
                    name="direction"
                    className="sr-only"
                    checked={direction === d}
                    onChange={() => setDirection(d)}
                  />
                  <Icon aria-hidden className="size-4" />
                  {d === "inbound" ? "Incoming" : "Outgoing"}
                </label>
              );
            })}
          </fieldset>
          {access.sites.length > 1 && (
            <label className="flex flex-col gap-1.5 text-sm font-semibold text-ink">
              Selling branch
              <select
                value={site}
                onChange={(e) => setSite(e.target.value)}
                className="min-h-11 rounded-control border border-line bg-white px-3 font-medium"
              >
                {access.sites.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </select>
            </label>
          )}
          <button type="submit" className="btn btn-primary" disabled={start.isPending}>
            <Phone aria-hidden className="size-5" /> Start call
          </button>
        </div>
        {customer && !picked && error && (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        )}
        <ErrorNotice error={start.error} friendly={CALL_ERROR} />
        <p className="text-sm text-ink-subtle">
          Not a customer yet?{" "}
          <Link to="/customers/new" className="link">
            Add the caller as a customer
          </Link>{" "}
          (active, cash terms), then start the call.
        </p>
      </form>
    </section>
  );
}

/** Recent calls and the agent's open orders, below the callbacks. */
function Secondary({ recent }: { recent: CallRecord[] }) {
  const me = useCurrentMe();
  const sales = salesAccess(me);
  const orders = useSalesOrders({ mine: true, limit: 50 }, sales.read);
  const open = (orders.data?.items ?? []).filter((o) => o.status !== "cancelled");
  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-2">
      <section aria-labelledby="recent-heading" className="glass px-5 py-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 id="recent-heading" className="text-lg font-bold">
            Recent calls
          </h2>
          <Link to="/telesales/history" className="btn btn-ghost px-3">
            All calls
          </Link>
        </div>
        {recent.length === 0 ? (
          <p className="mt-3">No calls yet.</p>
        ) : (
          <ul aria-label="Recent calls" className="mt-3 flex flex-col divide-y divide-line">
            {recent.map((c) => (
              <li key={c.id} className="flex items-center gap-3 py-2.5 text-sm">
                <span className="w-12 tabular-nums">{formatTime(c.started_at)}</span>
                <CallDirectionIcon direction={c.direction} />
                <Link
                  to="/telesales/calls/$callId"
                  params={{ callId: c.id }}
                  className="min-w-0 flex-1 truncate font-semibold"
                >
                  {c.customer_name}
                </Link>
                {c.outcome && <OutcomeLabel outcome={c.outcome} />}
              </li>
            ))}
          </ul>
        )}
      </section>
      {sales.read && (
        <section aria-labelledby="my-orders-heading" className="glass px-5 py-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 id="my-orders-heading" className="text-lg font-bold">
              My orders in progress
            </h2>
            <Link to="/sales/orders" search={{ mine: true }} className="btn btn-ghost px-3">
              All orders
            </Link>
          </div>
          {open.length === 0 ? (
            <p className="mt-3">No open orders.</p>
          ) : (
            <ul className="mt-3 flex flex-col divide-y divide-line">
              {open.slice(0, 8).map((o) => (
                <li key={o.id} className="flex flex-wrap items-center gap-3 py-2.5 text-sm">
                  <Link
                    to="/sales/orders/$orderId"
                    params={{ orderId: o.id }}
                    className="font-semibold"
                  >
                    {o.reference}
                  </Link>
                  <span className="min-w-0 flex-1 truncate">{o.customer_name}</span>
                  <span className="tabular-nums">
                    {o.total ? `${formatKes(o.total)} excl. VAT` : "—"}
                  </span>
                  <OrderStatusPill status={o.status} />
                </li>
              ))}
            </ul>
          )}
        </section>
      )}
    </div>
  );
}
