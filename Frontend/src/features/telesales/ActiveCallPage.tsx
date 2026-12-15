//! Active call (design T2): the call bar (customer, number, running time, End call), the
//! customer's context and credit, the callback the call works on, and the orders taken in it.
//! An order is taken with the ordinary order form (O2) and review (O3), opened for this
//! customer by phone: they carry T2's states (out of stock with a backorder, a hand price
//! with its override reason, over the credit limit, customer on hold). Ending the call records
//! its outcome, notes and the order taken.

import { Link } from "@tanstack/react-router";
import { CalendarClock, Phone, PhoneOff, Plus } from "lucide-react";
import { Suspense, useEffect, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCustomer } from "../customers/api";
import { CustomerChip } from "../customers/CustomerChip";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import * as SalesLazy from "../sales/lazy";
import { salesAccess } from "../sales/orders";
import { useCall, useCallbacks, type CallRecord } from "./api";
import { CompleteCallbackDialog, ScheduleCallbackDialog } from "./CallbackDialogs";
import { EndCallDialog } from "./EndCallDialog";
import { CallDirectionIcon, CallbackStatusPill, OutcomeLabel } from "./parts";
import { elapsed, formatDayTime, formatDuration, formatTime } from "./telesales";
import { TelesalesShell } from "./TelesalesShell";

export function ActiveCallPage({ id }: { id: string }) {
  const call = useCall(id);
  return (
    <TelesalesShell tab="desk" crumbs={[{ label: call.data?.reference ?? "Call" }]}>
      {call.isPending ? (
        <Loading />
      ) : call.error ? (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <ErrorNotice error={call.error} />
          <Link to="/telesales" className="btn btn-outline">
            Back to the call desk
          </Link>
        </div>
      ) : (
        <CallView call={call.data} />
      )}
    </TelesalesShell>
  );
}

function Timer({ since }: { since: string }) {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const t = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(t);
  }, []);
  return (
    <span className="tabular-nums" aria-label="Call time">
      ◷ {formatDuration(elapsed(since, now))}
    </span>
  );
}

function CallView({ call: c }: { call: CallRecord }) {
  const me = useCurrentMe();
  const sales = salesAccess(me);
  const customer = useCustomer(c.customer_id);
  const live = c.status === "in_progress";
  const mine = c.agent_id === me.user_id;
  const [ending, setEnding] = useState(false);
  const [scheduling, setScheduling] = useState(false);
  const callbacks = useCallbacks({ customer_id: c.customer_id, state: "open" });
  const worked = c.callback_id
    ? ((callbacks.data ?? []).find((b) => b.id === c.callback_id) ?? null)
    : null;
  const [completing, setCompleting] = useState(false);
  const canOrder = sales.create(c.site_id);
  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5">
      <section
        aria-label="Call"
        className="glass flex flex-wrap items-center justify-between gap-3 border-l-4 border-brand-500 px-5 py-4"
      >
        <div className="flex min-w-0 flex-wrap items-center gap-3">
          <Phone aria-hidden className="size-5 text-brand-600" />
          <div className="min-w-0">
            <h1 className="truncate text-xl font-bold">
              {live ? "On call" : "Call ended"} · {c.customer_name}
            </h1>
            <p className="flex flex-wrap items-center gap-2 text-sm text-ink-subtle">
              <CallDirectionIcon direction={c.direction} />
              <span>{c.reference}</span>
              {c.phone && <span>· {c.phone}</span>}
              <span>· {c.agent_name}</span>
              <span>· started {formatTime(c.started_at)}</span>
            </p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-3 font-semibold">
          {live ? (
            <>
              <Timer since={c.started_at} />
              {mine && (
                <button type="button" className="btn btn-danger" onClick={() => setEnding(true)}>
                  <PhoneOff aria-hidden className="size-5" /> End call
                </button>
              )}
            </>
          ) : (
            <span className="flex flex-wrap items-center gap-2">
              {formatDuration(c.duration_seconds)}
              {c.outcome && <OutcomeLabel outcome={c.outcome} />}
            </span>
          )}
        </div>
      </section>

      {!live && (c.notes || c.order_reference) && (
        <section className="glass px-5 py-4 text-sm" aria-label="Call notes">
          {c.ended_at && <p className="text-ink-subtle">Ended {formatDayTime(c.ended_at)}</p>}
          {c.notes && <p className="mt-1 whitespace-pre-line">{c.notes}</p>}
          {c.order_id && c.order_reference && (
            <p className="mt-1">
              Order taken:{" "}
              <Link to="/sales/orders/$orderId" params={{ orderId: c.order_id }} className="link">
                {c.order_reference}
              </Link>
            </p>
          )}
        </section>
      )}

      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <div className="flex min-w-0 flex-col gap-5">
          {live && canOrder && (
            <section className="glass flex flex-wrap items-center justify-between gap-3 px-5 py-4">
              <p>
                Take the order in the order form: prices, stock, credit and approvals are checked
                there.
              </p>
              <Link
                to="/sales/orders/new"
                search={{ channel: "phone", customer: c.customer_id, call: c.id }}
                className="btn btn-primary"
              >
                <Plus aria-hidden className="size-5" /> New order in this call
              </Link>
            </section>
          )}
          {sales.read && (
            <Suspense fallback={<Loading />}>
              <SalesLazy.CustomerOrders customerId={c.customer_id} />
            </Suspense>
          )}
        </div>
        <aside className="flex min-w-0 flex-col gap-5">
          <section aria-labelledby="who-heading" className="glass flex flex-col gap-3 px-5 py-5">
            <h2 id="who-heading" className="text-lg font-bold">
              Customer
            </h2>
            {customer.data ? (
              <CustomerChip
                customer={{
                  id: customer.data.id,
                  code: customer.data.code,
                  name: customer.data.name,
                  status: customer.data.status,
                  credit: customer.data.credit,
                }}
              />
            ) : (
              <p>{c.customer_name}</p>
            )}
            {customer.data?.status === "on_hold" && (
              <p
                role="alert"
                className="rounded-control bg-warning-50 px-3 py-2 text-sm font-semibold text-warning"
              >
                On hold: you can save a draft order, but it can&apos;t be confirmed until the hold
                is lifted.
              </p>
            )}
            <Link
              to="/customers/$customerId"
              params={{ customerId: c.customer_id }}
              search={{ tab: "calls" }}
              className="btn btn-ghost self-start px-3"
            >
              Calls &amp; callbacks
            </Link>
          </section>
          <section aria-labelledby="cb-heading" className="glass flex flex-col gap-3 px-5 py-5">
            <h2 id="cb-heading" className="text-lg font-bold">
              Callbacks
            </h2>
            {worked && (
              <div className="rounded-control border border-line bg-white/60 p-3 text-sm">
                <p className="font-semibold">This call works on: {worked.reason}</p>
                <p className="text-ink-subtle">Due {formatDayTime(worked.due_at)}</p>
                <button
                  type="button"
                  className="btn btn-outline mt-2"
                  onClick={() => setCompleting(true)}
                >
                  Complete callback
                </button>
              </div>
            )}
            {(callbacks.data ?? [])
              .filter((b) => b.id !== c.callback_id)
              .slice(0, 5)
              .map((b) => (
                <p key={b.id} className="flex items-center justify-between gap-2 text-sm">
                  <span className="min-w-0 truncate">
                    {formatDayTime(b.due_at)} · {b.reason}
                  </span>
                  <CallbackStatusPill status={b.status} />
                </p>
              ))}
            <button
              type="button"
              className="btn btn-outline self-start"
              onClick={() => setScheduling(true)}
            >
              <CalendarClock aria-hidden className="size-5" /> Schedule callback
            </button>
          </section>
        </aside>
      </div>
      {ending && <EndCallDialog call={c} onClose={() => setEnding(false)} />}
      {scheduling && (
        <ScheduleCallbackDialog
          open
          onOpenChange={setScheduling}
          customer={{ id: c.customer_id, name: c.customer_name }}
          siteId={c.site_id}
          callId={c.id}
        />
      )}
      {completing && worked && (
        <CompleteCallbackDialog
          callback={worked}
          callId={c.id}
          onClose={() => setCompleting(false)}
        />
      )}
    </div>
  );
}
