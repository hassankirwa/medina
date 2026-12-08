//! Call history (design T4): calls newest first, the agent's own by default; filters for the
//! customer or number, direction and outcome, all in the URL. The API pages by agent and
//! customer; direction, outcome and text narrow the loaded page.

import { Link, useNavigate } from "@tanstack/react-router";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Loading } from "../products/ProductsShell";
import { useCalls } from "./api";
import { DirectionLabel, OutcomeLabel } from "./parts";
import {
  filterCalls,
  formatDayTime,
  formatDuration,
  OUTCOME_LABEL,
  OUTCOMES,
  type HistorySearch,
} from "./telesales";
import { TelesalesShell } from "./TelesalesShell";

export function CallHistoryPage(search: HistorySearch) {
  const navigate = useNavigate();
  const mine = search.mine !== false;
  const list = useCalls({ mine, limit: 200 });
  const set = (patch: HistorySearch) =>
    void navigate({ to: "/telesales/history", search: { ...search, ...patch } });
  const rows = filterCalls(list.data?.items ?? [], search);
  const select = "min-h-11 rounded-control border border-line bg-white px-3 font-medium";
  return (
    <TelesalesShell tab="history" crumbs={[{ label: "Call history" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Call history</h1>
        </header>
        <div className="flex flex-wrap gap-2" role="search" aria-label="Filter calls">
          <input
            type="search"
            aria-label="Customer or number"
            placeholder="Customer or number"
            defaultValue={search.q ?? ""}
            onChange={(e) => set({ q: e.target.value || undefined })}
            className={`${select} min-w-56 flex-1`}
          />
          <select
            aria-label="Direction"
            value={search.direction ?? ""}
            onChange={(e) =>
              set({
                direction: (e.target.value || undefined) as HistorySearch["direction"],
              })
            }
            className={select}
          >
            <option value="">Any direction</option>
            <option value="inbound">Incoming</option>
            <option value="outbound">Outgoing</option>
          </select>
          <select
            aria-label="Agent"
            value={mine ? "me" : "all"}
            onChange={(e) => set({ mine: e.target.value === "all" ? false : undefined })}
            className={select}
          >
            <option value="me">Agent: me</option>
            <option value="all">Everyone at my branches</option>
          </select>
          <select
            aria-label="Outcome"
            value={search.outcome ?? ""}
            onChange={(e) =>
              set({ outcome: (e.target.value || undefined) as HistorySearch["outcome"] })
            }
            className={select}
          >
            <option value="">Any outcome</option>
            {OUTCOMES.map((o) => (
              <option key={o} value={o}>
                {OUTCOME_LABEL[o]}
              </option>
            ))}
          </select>
        </div>
        <section className="glass px-5 py-5 sm:px-7" aria-label="Calls">
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} />
          ) : rows.length === 0 ? (
            <p>No calls match.</p>
          ) : (
            <CallTable rows={rows} />
          )}
        </section>
      </div>
    </TelesalesShell>
  );
}

export function CallTable({
  rows,
  customer = true,
}: {
  rows: ReturnType<typeof filterCalls>;
  customer?: boolean;
}) {
  return (
    <div className="relative overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[44rem] border-collapse text-sm">
        <caption className="sr-only">Calls, newest first</caption>
        <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
          <tr>
            {[
              "Time",
              "Call",
              "Direction",
              ...(customer ? ["Customer"] : []),
              "Agent",
              "Duration",
              "Outcome",
              "Linked order",
            ].map((h) => (
              <th key={h} scope="col" className="px-3 py-2">
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {rows.map((c) => (
            <tr key={c.id} data-testid="call-row">
              <td className="px-3 py-2.5 whitespace-nowrap">{formatDayTime(c.started_at)}</td>
              <td className="px-3 py-2.5">
                <Link
                  to="/telesales/calls/$callId"
                  params={{ callId: c.id }}
                  className="font-semibold"
                >
                  {c.reference}
                </Link>
              </td>
              <td className="px-3 py-2.5">
                <DirectionLabel direction={c.direction} />
              </td>
              {customer && <td className="px-3 py-2.5">{c.customer_name}</td>}
              <td className="px-3 py-2.5">{c.agent_name}</td>
              <td className="px-3 py-2.5 tabular-nums">
                {c.status === "in_progress" ? "On call" : formatDuration(c.duration_seconds)}
              </td>
              <td className="px-3 py-2.5">
                {c.outcome ? <OutcomeLabel outcome={c.outcome} /> : "—"}
              </td>
              <td className="px-3 py-2.5">
                {c.order_id && c.order_reference ? (
                  <Link to="/sales/orders/$orderId" params={{ orderId: c.order_id }}>
                    {c.order_reference}
                  </Link>
                ) : (
                  "—"
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
