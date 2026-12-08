//! Finance → Bills → Payment runs (design P3; plan `finance` phase 4.4): runs newest first, with
//! the account they pay from, the pay date, suppliers and bills, total and status. Finance
//! proposes a run; the director approves it.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Banknote, Plus } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { PayablesNav } from "./PayablesNav";
import { Pill } from "./Pill";
import {
  RUN_ERROR,
  RUN_STATUSES,
  RUN_STATUS_LABEL,
  RUN_STATUS_TONE,
  runAccess,
  runCount,
} from "./runs";
import { useRuns, type RunStatus, type RunSummary } from "./runsApi";

export interface RunsSearch {
  status?: RunStatus;
  after?: string;
}

export function PaymentRunsPage(search: RunsSearch) {
  const access = runAccess(useCurrentMe());
  const navigate = useNavigate();
  const list = useRuns({ status: search.status, after: search.after }, access.read);
  const go = (next: RunsSearch) =>
    void navigate({ to: "/finance/payment-runs", search: { ...search, ...next }, replace: true });
  const items = list.data?.items ?? [];

  return (
    <FinanceShell tab="bills" crumbs={[{ label: "Payment runs" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <PayablesNav current="runs" />
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Payment runs</h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Finance proposes the posted bills due by a date, paid from one bank or M-Pesa account.
              The director approves; marking the run paid posts one payment per supplier.
            </p>
          </div>
          {access.manage && (
            <Link to="/finance/payment-runs/new" className="btn btn-primary">
              <Plus aria-hidden className="size-5" /> Propose a run
            </Link>
          )}
        </header>

        <label className="flex max-w-xs flex-col gap-1 font-semibold">
          Status
          <select
            className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200"
            value={search.status ?? ""}
            onChange={(e) =>
              go({
                status: (e.target.value || undefined) as RunStatus | undefined,
                after: undefined,
              })
            }
          >
            <option value="">All statuses</option>
            {RUN_STATUSES.map((s) => (
              <option key={s} value={s}>
                {RUN_STATUS_LABEL[s]}
              </option>
            ))}
          </select>
        </label>

        <section aria-labelledby="runs-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="runs-heading" className="flex items-center gap-2 text-xl font-bold">
            <Banknote aria-hidden className="size-5 text-brand-600" /> Runs
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={RUN_ERROR} />
          ) : items.length === 0 ? (
            <p className="mt-3">
              {search.status ? "No runs with this status." : "No payment runs yet."}
            </p>
          ) : (
            <>
              <RunTable items={items} />
              {(search.after || list.data?.next_cursor) && (
                <nav aria-label="Pages" className="mt-4 flex flex-wrap gap-2">
                  {search.after && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() => go({ after: undefined })}
                    >
                      Newest runs
                    </button>
                  )}
                  {list.data?.next_cursor && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() => go({ after: list.data.next_cursor ?? undefined })}
                    >
                      Older runs
                    </button>
                  )}
                </nav>
              )}
            </>
          )}
        </section>
      </div>
    </FinanceShell>
  );
}

function RunTable({ items }: { items: RunSummary[] }) {
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[48rem] border-collapse text-sm">
        <caption className="sr-only">Payment runs, newest first</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            {["Run", "Pay from", "Pay date", "Bills", "Proposed by"].map((h) => (
              <th key={h} scope="col" className={th}>
                {h}
              </th>
            ))}
            <th scope="col" className={clsx(th, "text-right")}>
              Total (KES)
            </th>
            <th scope="col" className={th}>
              Status
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((r) => (
            <tr key={r.id} className="align-top hover:bg-brand-50/40">
              <td className="px-3 py-2.5 whitespace-nowrap">
                <Link
                  to="/finance/payment-runs/$runId"
                  params={{ runId: r.id }}
                  className="font-semibold tabular-nums"
                >
                  {r.code}
                </Link>
              </td>
              <td className="px-3 py-2.5">{r.journal_name}</td>
              <td className="px-3 py-2.5 whitespace-nowrap">{formatDate(r.pay_date)}</td>
              <td className="px-3 py-2.5">{runCount(r.supplier_count, r.bill_count)}</td>
              <td className="px-3 py-2.5">{r.proposed_by_name}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">{amount(r.total)}</td>
              <td className="px-3 py-2.5">
                <Pill tone={RUN_STATUS_TONE[r.status]}>{RUN_STATUS_LABEL[r.status]}</Pill>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
