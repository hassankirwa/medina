//! Callbacks (design T3's list): the agent's (or everyone's) callbacks, open ones earliest due
//! first or closed ones newest first, with reschedule, complete and cancel. Filters in the URL.

import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Loading } from "../products/ProductsShell";
import { useCallbacks, type Callback } from "./api";
import {
  CancelCallbackDialog,
  CompleteCallbackDialog,
  RescheduleCallbackDialog,
} from "./CallbackDialogs";
import { CallbackStatusPill } from "./parts";
import { formatDayTime, type CallbacksSearch } from "./telesales";
import { TelesalesShell } from "./TelesalesShell";

export function CallbacksPage(search: CallbacksSearch) {
  const navigate = useNavigate();
  const state = search.state ?? "open";
  const list = useCallbacks({ state, mine: !search.everyone, limit: 200 });
  const set = (patch: CallbacksSearch) =>
    void navigate({ to: "/telesales/callbacks", search: { ...search, ...patch } });
  return (
    <TelesalesShell tab="callbacks" crumbs={[{ label: "Callbacks" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Callbacks</h1>
            <p className="mt-1">Promises to call a customer back, earliest due first.</p>
          </div>
          <div className="flex flex-wrap gap-2">
            <select
              aria-label="Which callbacks"
              value={state}
              onChange={(e) => set({ state: e.target.value === "closed" ? "closed" : undefined })}
              className="min-h-11 rounded-control border border-line bg-white px-3 font-medium"
            >
              <option value="open">Open</option>
              <option value="closed">Completed or cancelled</option>
            </select>
            <select
              aria-label="Assigned to"
              value={search.everyone ? "all" : "me"}
              onChange={(e) => set({ everyone: e.target.value === "all" ? true : undefined })}
              className="min-h-11 rounded-control border border-line bg-white px-3 font-medium"
            >
              <option value="me">Assigned to me</option>
              <option value="all">Everyone at my branches</option>
            </select>
          </div>
        </header>
        <section className="glass px-5 py-5 sm:px-7" aria-label="Callbacks list">
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} />
          ) : list.data.length === 0 ? (
            <p>{state === "open" ? "No open callbacks." : "Nothing completed or cancelled yet."}</p>
          ) : (
            <ul className="flex flex-col divide-y divide-line">
              {list.data.map((c) => (
                <CallbackItem key={c.id} callback={c} />
              ))}
            </ul>
          )}
        </section>
      </div>
    </TelesalesShell>
  );
}

export function CallbackItem({ callback: c }: { callback: Callback }) {
  const [dialog, setDialog] = useState<"move" | "done" | "cancel" | null>(null);
  const open = c.status === "open" || c.status === "in_progress";
  return (
    <li className="flex flex-wrap items-center gap-3 py-3" data-testid="callback-item">
      <span className="w-36 text-sm font-semibold tabular-nums">{formatDayTime(c.due_at)}</span>
      <div className="min-w-0 flex-1">
        <p className="truncate font-semibold">
          <Link to="/customers/$customerId" params={{ customerId: c.customer_id }}>
            {c.customer_name}
          </Link>
        </p>
        <p className="truncate text-sm text-ink-subtle">
          {c.reason} · {c.assignee_name}
          {c.outcome ? ` · ${c.outcome}` : ""}
        </p>
      </div>
      <CallbackStatusPill status={c.status} />
      {open && (
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn btn-outline px-3" onClick={() => setDialog("done")}>
            Complete
          </button>
          <button type="button" className="btn btn-ghost px-3" onClick={() => setDialog("move")}>
            Reschedule
          </button>
          <button type="button" className="btn btn-ghost px-3" onClick={() => setDialog("cancel")}>
            Cancel…
          </button>
        </div>
      )}
      {dialog === "move" && (
        <RescheduleCallbackDialog callback={c} onClose={() => setDialog(null)} />
      )}
      {dialog === "done" && <CompleteCallbackDialog callback={c} onClose={() => setDialog(null)} />}
      {dialog === "cancel" && <CancelCallbackDialog callback={c} onClose={() => setDialog(null)} />}
    </li>
  );
}
