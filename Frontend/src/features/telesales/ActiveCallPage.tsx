//! Active call (design T2): the call bar (customer, number, running time, End call), the
//! customer's context and credit, the callback the call works on, and the orders taken in it.
//! An order is taken with the ordinary order form (O2) and review (O3), opened for this
//! customer by phone: they carry T2's states (out of stock with a backorder, a hand price
//! with its override reason, over the credit limit, customer on hold). Ending the call records
//! its outcome, notes and the order taken.

import { Link } from "@tanstack/react-router";
import { CalendarClock, Phone, PhoneOff, Plus } from "lucide-react";
import { Suspense, useEffect, useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCustomer } from "../customers/api";
import { CustomerChip } from "../customers/CustomerChip";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { useSalesOrders } from "../sales/api";
import * as SalesLazy from "../sales/lazy";
import { salesAccess } from "../sales/orders";
import { useCall, useCallbacks, useEndCall, type CallOutcome, type CallRecord } from "./api";
import { CompleteCallbackDialog, ScheduleCallbackDialog } from "./CallbackDialogs";
import { CallDirectionIcon, CallbackStatusPill, OutcomeLabel } from "./parts";
import {
  CALL_ERROR,
  elapsed,
  formatDayTime,
  formatDuration,
  formatTime,
  OUTCOME_LABEL,
  OUTCOMES,
} from "./telesales";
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

function EndCallDialog({ call: c, onClose }: { call: CallRecord; onClose: () => void }) {
  const me = useCurrentMe();
  const sales = salesAccess(me);
  const orders = useSalesOrders({ customer_id: c.customer_id, mine: true, limit: 20 }, sales.read);
  // Orders this agent wrote for the customer since the call started.
  const taken = (orders.data?.items ?? []).filter(
    (o) => new Date(o.created_at).getTime() >= new Date(c.started_at).getTime() - 60_000,
  );
  const [outcome, setOutcome] = useState<CallOutcome | "">(taken.length ? "order_taken" : "");
  const [order, setOrder] = useState("");
  const [notes, setNotes] = useState("");
  const [errors, setErrors] = useState<{ outcome?: string; order?: string }>({});
  const end = useEndCall(c.id);
  const idem = useIdempotencyKey();
  const chosenOrder = order || (taken.length === 1 ? (taken[0]?.id ?? "") : "");
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="End call"
      description={`${c.reference} · ${c.customer_name}`}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          const found: typeof errors = {};
          if (!outcome) found.outcome = "Choose how the call ended.";
          if (outcome === "order_taken" && !chosenOrder) found.order = "Choose the order taken.";
          setErrors(found);
          if (Object.keys(found).length || !outcome) return;
          end.mutate(
            {
              key: idem.key(),
              body: {
                expected_version: c.version,
                outcome,
                ...(notes.trim() ? { notes: notes.trim() } : {}),
                ...(chosenOrder ? { order_id: chosenOrder } : {}),
              },
            },
            { onSuccess: onClose, onError: () => idem.renew() },
          );
        }}
      >
        <SelectField
          label="Outcome"
          value={outcome}
          error={errors.outcome}
          placeholder="Choose…"
          options={OUTCOMES.map((o) => ({ value: o, label: OUTCOME_LABEL[o] }))}
          onChange={(v) => setOutcome(v as CallOutcome)}
        />
        {sales.read && (
          <SelectField
            label={outcome === "order_taken" ? "Order taken" : "Linked order (optional)"}
            value={chosenOrder}
            error={errors.order}
            placeholder={taken.length ? "Choose…" : "No order written in this call"}
            options={taken.map((o) => ({ value: o.id, label: `${o.reference} · ${o.status}` }))}
            onChange={setOrder}
          />
        )}
        <Field label="Notes (optional)">
          {(p) => (
            <textarea
              {...p}
              rows={3}
              className={inputClass}
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
            />
          )}
        </Field>
        <p className="text-sm text-ink-subtle">The duration is counted from the start to now.</p>
        <ErrorNotice error={end.error} friendly={CALL_ERROR} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back to the call
          </button>
          <button type="submit" className="btn btn-danger" disabled={end.isPending}>
            End call
          </button>
        </div>
      </form>
    </Dialog>
  );
}
