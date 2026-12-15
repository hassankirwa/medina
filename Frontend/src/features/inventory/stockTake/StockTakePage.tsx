//! Stock take (/inventory/stock-take?status=&site=): the counts at the sites where the reader
//! counts or reviews, newest first, with how far each has got. A table on wide screens, cards
//! on a phone. Counters and reviewers start a new count here.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ClipboardList, Plus, Snowflake } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { StatusScreen } from "../../../components/StatusScreen";
import { useCurrentMe } from "../../me/MeContext";
import { formatQty } from "../../products/labels";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { InventoryShell } from "../InventoryShell";
import { useStockCounts, type CountStatus, type StockCountSummary } from "./api";
import {
  COUNT_ERROR,
  COUNT_STATUSES,
  COUNT_STATUS_LABEL,
  COUNT_STATUS_TONE,
  progress,
  scopeText,
  startSites,
} from "./labels";

export interface StockTakeSearch {
  status?: CountStatus;
  site?: string;
}

const PAGE = 50;
const CRUMBS = [{ label: "Stock take" }];

export function StockTakePage(search: StockTakeSearch) {
  const me = useCurrentMe();
  const sites = startSites(me);
  if (sites.length === 0) {
    return (
      <InventoryShell tab="stocktake" crumbs={CRUMBS}>
        <NoAccess what="stock counts" />
      </InventoryShell>
    );
  }
  return (
    <InventoryShell tab="stocktake" crumbs={CRUMBS}>
      <StockTake search={search} sites={sites} />
    </InventoryShell>
  );
}

function StockTake({
  search,
  sites,
}: {
  search: StockTakeSearch;
  sites: Array<{ id: string; name: string }>;
}) {
  const navigate = useNavigate();
  const [limit, setLimit] = useState(PAGE);
  const list = useStockCounts({ status: search.status, site_id: search.site, limit });
  const go = (next: StockTakeSearch) => {
    setLimit(PAGE);
    void navigate({ to: "/inventory/stock-take", search: { ...search, ...next }, replace: true });
  };
  const items = list.data?.items ?? [];

  return (
    <div className="flex flex-col gap-5">
      <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div className="min-w-0">
          <h1 className="text-3xl font-extrabold tracking-tight">Stock take</h1>
          <p className="mt-1">
            Count what is on the shelves, then a reviewer checks the differences and posts them.
          </p>
        </div>
        <Link to="/inventory/stock-take/new" className="btn btn-primary">
          <Plus aria-hidden className="size-4" /> Start count
        </Link>
      </header>

      <div className="glass flex flex-col gap-3 px-4 py-4 sm:px-5 lg:flex-row lg:items-end">
        <nav aria-label="Count status" className="min-w-0 lg:flex-[3_1_0]">
          <ul className="flex flex-wrap gap-2">
            {[undefined, ...COUNT_STATUSES].map((s) => (
              <li key={s ?? "all"}>
                <button
                  type="button"
                  aria-pressed={search.status === s}
                  onClick={() => go({ status: s })}
                  className={clsx(
                    "chip min-h-11 px-4 text-sm",
                    search.status === s
                      ? "bg-brand-600 text-white"
                      : "border border-line bg-white text-ink hover:bg-brand-50",
                  )}
                >
                  {s ? COUNT_STATUS_LABEL[s] : "All counts"}
                </button>
              </li>
            ))}
          </ul>
        </nav>
        {sites.length > 1 && (
          <label className="flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink-muted lg:flex-[1_1_14rem]">
            Branch
            <select
              className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink"
              value={search.site ?? ""}
              onChange={(e) => go({ site: e.target.value || undefined })}
            >
              <option value="">All my branches</option>
              {sites.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>

      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} friendly={COUNT_ERROR} />
      ) : items.length === 0 ? (
        <div className="glass px-6 py-8">
          <StatusScreen icon={ClipboardList} title="No counts here">
            <p>
              {search.status || search.site
                ? "No count matches these filters."
                : "No stock count has been started yet. Start one to count a shelf, a room or the whole branch."}
            </p>
          </StatusScreen>
        </div>
      ) : (
        <section aria-label="Stock counts" className="flex flex-col gap-3">
          <CountTable items={items} />
          <CountCards items={items} />
          {list.data?.next_cursor != null && limit < 200 && (
            <button
              type="button"
              className="btn btn-outline self-center"
              disabled={list.isFetching}
              onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
            >
              {list.isFetching ? "Loading…" : "Show older counts"}
            </button>
          )}
        </section>
      )}
    </div>
  );
}

function StatusChips({ c }: { c: StockCountSummary }) {
  return (
    <span className="inline-flex flex-wrap gap-1.5">
      <span
        className={clsx(
          "chip px-2.5 py-0.5 text-xs whitespace-nowrap",
          COUNT_STATUS_TONE[c.status],
        )}
      >
        {COUNT_STATUS_LABEL[c.status]}
      </span>
      {c.frozen && (
        <span className="chip bg-info-50 px-2.5 py-0.5 text-xs whitespace-nowrap text-brand-700">
          <Snowflake aria-hidden className="size-3" /> Frozen
        </span>
      )}
    </span>
  );
}

function Progress({ c }: { c: StockCountSummary }) {
  const pct = progress(c);
  return (
    <span className="flex min-w-32 flex-col gap-1">
      <span className="text-sm">
        <span className="font-bold text-ink">{formatQty(c.counted_count)}</span> of{" "}
        {formatQty(c.line_count)} counted
      </span>
      <span
        role="progressbar"
        aria-label={`${c.reference} progress`}
        aria-valuenow={pct}
        aria-valuemin={0}
        aria-valuemax={100}
        className="h-1.5 overflow-hidden rounded-full bg-line"
      >
        <span className="block h-full bg-brand-600" style={{ width: `${pct}%` }} />
      </span>
    </span>
  );
}

function CountTable({ items }: { items: StockCountSummary[] }) {
  const th = "border-b border-line px-3 py-3 text-left whitespace-nowrap";
  const td = "border-b border-line/70 px-3 py-2.5";
  return (
    <div className="relative hidden overflow-x-auto rounded-lg border border-line bg-white md:block">
      <table className="w-full min-w-[52rem] border-separate border-spacing-0 text-sm">
        <caption className="sr-only">Stock counts, newest first</caption>
        <thead className="bg-brand-50 text-xs font-semibold text-ink-muted">
          <tr>
            <th scope="col" className={th}>
              Count
            </th>
            <th scope="col" className={th}>
              Branch
            </th>
            <th scope="col" className={clsx(th, "w-full")}>
              What is counted
            </th>
            <th scope="col" className={th}>
              Progress
            </th>
            <th scope="col" className={th}>
              Status
            </th>
            <th scope="col" className={th}>
              Started
            </th>
          </tr>
        </thead>
        <tbody>
          {items.map((c) => (
            <tr key={c.id} className="hover:bg-brand-50/40">
              <td className={clsx(td, "whitespace-nowrap")}>
                <Link
                  to="/inventory/stock-take/$countId"
                  params={{ countId: c.id }}
                  className="font-bold text-brand-700 hover:underline"
                >
                  {c.reference}
                </Link>
              </td>
              <td className={clsx(td, "whitespace-nowrap")}>{c.branch_name}</td>
              <td className={td}>{scopeText(c)}</td>
              <td className={td}>
                <Progress c={c} />
              </td>
              <td className={td}>
                <StatusChips c={c} />
              </td>
              <td className={clsx(td, "whitespace-nowrap")}>
                {formatDate(c.created_at.slice(0, 10))} · {c.created_by_name}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function CountCards({ items }: { items: StockCountSummary[] }) {
  return (
    <ul className="flex flex-col gap-2 md:hidden">
      {items.map((c) => (
        <li key={c.id}>
          <Link
            to="/inventory/stock-take/$countId"
            params={{ countId: c.id }}
            className="glass flex flex-col gap-2 px-4 py-3"
          >
            <span className="flex flex-wrap items-start justify-between gap-2">
              <span className="font-bold text-ink">{c.reference}</span>
              <StatusChips c={c} />
            </span>
            <span className="text-sm text-ink">
              {c.branch_name} · {scopeText(c)}
            </span>
            <Progress c={c} />
            <span className="text-xs text-ink-subtle">
              Started {formatDate(c.created_at.slice(0, 10))} by {c.created_by_name}
            </span>
          </Link>
        </li>
      ))}
    </ul>
  );
}
