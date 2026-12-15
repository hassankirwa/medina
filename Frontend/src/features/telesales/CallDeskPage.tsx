//! Call desk (designs T1, T1p): start a call (customer, direction, number), the agent's call in
//! progress, counters (overdue, due now, later today, calls today, orders in progress), today's
//! callbacks with "Call now", recent calls and the agent's open orders. Phone and desktop share
//! one card layout.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Phone, PhoneIncoming, PhoneOutgoing } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { TextField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCustomer, type CustomerSummary } from "../customers/api";
import { CustomerChip } from "../customers/CustomerChip";
import { CustomerPicker } from "../customers/CustomerPicker";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { useSalesOrders } from "../sales/api";
import { salesAccess } from "../sales/orders";
import { OrderStatusPill } from "../sales/parts";
import { useDesk, useStartCall, type CallDirection, type Callback } from "./api";
import { CallDirectionIcon, OutcomeLabel } from "./parts";
import {
  CALL_ERROR,
  callsToday,
  formatTime,
  telesalesAccess,
  type TelesalesAccess,
} from "./telesales";
import { TelesalesShell } from "./TelesalesShell";

export function CallDeskPage({ customer }: { customer?: string }) {
  const me = useCurrentMe();
  const access = telesalesAccess(me);
  const desk = useDesk(access.sites[0]?.id);
  return (
    <TelesalesShell tab="desk">
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">My call desk</h1>
          <p className="mt-1">
            Calls are recorded here by hand: start one when the phone rings or before you dial.
          </p>
        </header>
        {desk.data?.open_call && (
          <div
            role="status"
            className="glass flex flex-wrap items-center justify-between gap-3 border-l-4 border-brand-500 px-5 py-4"
          >
            <p className="font-semibold">
              You are on {desk.data.open_call.reference} with {desk.data.open_call.customer_name}.
            </p>
            <Link
              to="/telesales/calls/$callId"
              params={{ callId: desk.data.open_call.id }}
              className="btn btn-primary"
            >
              Return to call
            </Link>
          </div>
        )}
        <StartCall access={access} prefillId={customer} />
        {desk.isPending ? (
          <Loading />
        ) : desk.error ? (
          <ErrorNotice error={desk.error} />
        ) : (
          <DeskBody
            overdue={desk.data.overdue}
            dueNow={desk.data.due_now}
            later={desk.data.later_today}
            recent={desk.data.recent_calls}
            onCall={!!desk.data.open_call}
          />
        )}
      </div>
    </TelesalesShell>
  );
}

function StartCall({ access, prefillId }: { access: TelesalesAccess; prefillId?: string }) {
  const navigate = useNavigate();
  const prefill = useCustomer(prefillId ?? "");
  const [picked, setPicked] = useState<CustomerSummary | null>(null);
  const [direction, setDirection] = useState<CallDirection>("inbound");
  const [phone, setPhone] = useState("");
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
  return (
    <section
      aria-labelledby="start-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="start-heading" className="text-lg font-bold">
        Start a call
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
                void navigate({ to: "/telesales/calls/$callId", params: { callId: c.id } });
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
          <TextField label="Phone number (optional)" value={phone} onChange={setPhone} />
        </div>
        <div className="flex flex-wrap items-end justify-between gap-3">
          <fieldset className="flex flex-wrap gap-2">
            <legend className="mb-1.5 text-sm font-semibold text-ink">Direction</legend>
            {(["inbound", "outbound"] as const).map((d) => (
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
                {d === "inbound" ? (
                  <PhoneIncoming aria-hidden className="size-4" />
                ) : (
                  <PhoneOutgoing aria-hidden className="size-4" />
                )}
                {d === "inbound" ? "Incoming" : "Outgoing"}
              </label>
            ))}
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

function Counter({ n, label, tone }: { n: number; label: string; tone?: "danger" | "warning" }) {
  return (
    <div className="glass flex flex-col px-4 py-3" data-testid="desk-counter">
      <span
        className={clsx(
          "text-2xl font-extrabold tabular-nums",
          tone === "danger" && n > 0 && "text-danger",
          tone === "warning" && n > 0 && "text-warning",
        )}
      >
        {n}
      </span>
      <span className="text-sm font-semibold text-ink-subtle">{label}</span>
    </div>
  );
}

function DeskBody({
  overdue,
  dueNow,
  later,
  recent,
  onCall,
}: {
  overdue: Callback[];
  dueNow: Callback[];
  later: Callback[];
  recent: Parameters<typeof callsToday>[0];
  onCall: boolean;
}) {
  const me = useCurrentMe();
  const sales = salesAccess(me);
  const orders = useSalesOrders({ mine: true, limit: 50 }, sales.read);
  const open = (orders.data?.items ?? []).filter((o) => o.status !== "cancelled");
  const today: Array<[Callback, "overdue" | "due" | "later"]> = [
    ...overdue.map((c) => [c, "overdue"] as [Callback, "overdue"]),
    ...dueNow.map((c) => [c, "due"] as [Callback, "due"]),
    ...later.map((c) => [c, "later"] as [Callback, "later"]),
  ];
  return (
    <>
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-5">
        <Counter n={overdue.length} label="Overdue callbacks" tone="danger" />
        <Counter n={dueNow.length} label="Due now" tone="warning" />
        <Counter n={later.length} label="Later today" />
        <Counter n={callsToday(recent)} label="Calls today" />
        {sales.read && <Counter n={open.length} label="My orders in progress" />}
      </div>
      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
        <section aria-labelledby="today-heading" className="glass px-5 py-5 sm:px-7">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 id="today-heading" className="text-lg font-bold">
              Callbacks today
            </h2>
            <Link to="/telesales/callbacks" className="btn btn-ghost px-3">
              All callbacks
            </Link>
          </div>
          {today.length === 0 ? (
            <p className="mt-3">No callbacks due today.</p>
          ) : (
            <ul aria-label="Callbacks today" className="mt-3 flex flex-col divide-y divide-line">
              {today.map(([c, when]) => (
                <CallbackRow key={c.id} callback={c} when={when} disabled={onCall} />
              ))}
            </ul>
          )}
        </section>
        <div className="flex min-w-0 flex-col gap-5">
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
                      <span className="tabular-nums">{o.total ? formatKes(o.total) : "—"}</span>
                      <OrderStatusPill status={o.status} />
                    </li>
                  ))}
                </ul>
              )}
            </section>
          )}
        </div>
      </div>
    </>
  );
}

function CallbackRow({
  callback: c,
  when,
  disabled,
}: {
  callback: Callback;
  when: "overdue" | "due" | "later";
  disabled: boolean;
}) {
  const navigate = useNavigate();
  const start = useStartCall();
  const idem = useIdempotencyKey();
  return (
    <li className="flex flex-wrap items-center gap-3 py-3" data-testid="desk-callback">
      <span
        className={clsx(
          "w-28 text-sm font-semibold tabular-nums",
          when === "overdue" ? "text-danger" : when === "due" ? "text-warning" : "text-ink-subtle",
        )}
      >
        {formatTime(c.due_at)}
        {when === "overdue" ? " · overdue" : when === "due" ? " · due now" : ""}
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate font-semibold">{c.customer_name}</p>
        <p className="truncate text-sm text-ink-subtle">{c.reason}</p>
      </div>
      <button
        type="button"
        className={when === "later" ? "btn btn-outline" : "btn btn-primary"}
        disabled={disabled || start.isPending}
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
              },
            },
            {
              onSuccess: (call) =>
                void navigate({ to: "/telesales/calls/$callId", params: { callId: call.id } }),
              onError: () => idem.renew(),
            },
          )
        }
      >
        <Phone aria-hidden className="size-4" /> {when === "later" ? "Call" : "Call now"}
      </button>
      {start.error && <ErrorNotice error={start.error} friendly={CALL_ERROR} className="w-full" />}
    </li>
  );
}
