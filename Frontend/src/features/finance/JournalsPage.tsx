//! Finance → Journals (design J1; plan `finance` phase 2): every posted entry, newest first,
//! with its journal, source document, customer or supplier, branch, total and status. Filters
//! (search, journal, status, month, branch, account) live in the URL; the search runs on the
//! server over entry numbers and customer and supplier names. Drafts appear here once the
//! documents that post them exist (later phases).

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { BookOpen, Search } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate, localToday } from "../products/stockLabels";
import { useEntries, useFinanceAccounts, useFinanceJournals } from "./api";
import {
  ENTRY_STATUSES,
  ENTRY_STATUS_LABEL,
  ENTRY_STATUS_TONE,
  FINANCE_ERROR,
  amount,
  financeAccess,
  monthLabel,
  partnerLabel,
  recentMonths,
  sourceLabel,
  type EntryStatus,
  type EntrySummary,
} from "./finance";
import { FinanceShell } from "./FinanceShell";

export interface JournalsSearch {
  q?: string;
  journal?: string;
  status?: EntryStatus;
  /** `YYYY-MM`. */
  period?: string;
  branch?: string;
  account?: string;
  /** The cursor of the page shown: entries older than this one. */
  after?: string;
}

const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function JournalsPage(search: JournalsSearch) {
  const me = useCurrentMe();
  const access = financeAccess(me);
  const navigate = useNavigate();
  const list = useEntries(
    {
      q: search.q?.trim() || undefined,
      journal_id: search.journal,
      status: search.status,
      period: search.period,
      branch_id: search.branch,
      account_id: search.account,
      after: search.after,
    },
    access.read,
  );
  const journals = useFinanceJournals(access.read);
  const accounts = useFinanceAccounts(access.read);
  // A filter change starts again from the newest entries.
  const go = (next: JournalsSearch) =>
    void navigate({
      to: "/finance/journals",
      search: { ...search, after: undefined, ...next },
      replace: true,
    });
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  const items = list.data?.items ?? [];
  const filtered = !!(
    search.q ||
    search.journal ||
    search.status ||
    search.period ||
    search.branch ||
    search.account
  );

  return (
    <FinanceShell tab="journals" crumbs={[{ label: "Journals" }]}>
      <div className="flex min-w-0 flex-col gap-5">
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Journal entries</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            Every posted document creates one. Posted entries never change: a mistake is corrected
            by reversing the entry, with a reason.
            {!access.manage && " You can read these entries; only finance can reverse them."}
          </p>
        </header>

        <form
          role="search"
          aria-label="Entry filters"
          className="flex flex-wrap items-center gap-2.5"
          onSubmit={(e) => e.preventDefault()}
        >
          <label className="relative min-w-0 flex-[1_1_16rem]">
            <span className="sr-only">Entry number, customer or supplier</span>
            <Search
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
            />
            <input
              type="search"
              className={`${inputClass} pl-9`}
              placeholder="Entry, customer or supplier"
              maxLength={100}
              value={search.q ?? ""}
              onChange={(e) => go({ q: e.target.value || undefined })}
            />
          </label>
          <select
            aria-label="Journal"
            className={select}
            value={search.journal ?? ""}
            onChange={(e) => go({ journal: e.target.value || undefined })}
          >
            <option value="">All journals</option>
            {(journals.data ?? []).map((j) => (
              <option key={j.id} value={j.id}>
                {j.name}
              </option>
            ))}
          </select>
          <select
            aria-label="Status"
            className={select}
            value={search.status ?? ""}
            onChange={(e) =>
              go({ status: (e.target.value || undefined) as EntryStatus | undefined })
            }
          >
            <option value="">All statuses</option>
            {ENTRY_STATUSES.map((s) => (
              <option key={s} value={s}>
                {ENTRY_STATUS_LABEL[s]}
              </option>
            ))}
          </select>
          <select
            aria-label="Period"
            className={select}
            value={search.period ?? ""}
            onChange={(e) => go({ period: e.target.value || undefined })}
          >
            <option value="">All periods</option>
            {recentMonths(localToday()).map((m) => (
              <option key={m} value={m}>
                {monthLabel(m)}
              </option>
            ))}
          </select>
          {branches.length > 1 && (
            <select
              aria-label="Branch"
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
          <select
            aria-label="Account"
            className={select}
            value={search.account ?? ""}
            onChange={(e) => go({ account: e.target.value || undefined })}
          >
            <option value="">Any account</option>
            {(accounts.data ?? []).map((a) => (
              <option key={a.id} value={a.id}>
                {a.code} {a.name}
              </option>
            ))}
          </select>
        </form>

        <section aria-labelledby="entries-heading" className="min-w-0">
          <h2 id="entries-heading" className="flex items-center gap-2 text-xl font-bold">
            <BookOpen aria-hidden className="size-5 text-brand-600" /> Entries
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={FINANCE_ERROR} />
          ) : items.length === 0 ? (
            <div className="mt-3 space-y-2">
              <p>
                {filtered
                  ? "No entries match these filters."
                  : "No entries yet. They appear as documents are posted."}
              </p>
              {filtered && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() =>
                    go({
                      q: undefined,
                      journal: undefined,
                      status: undefined,
                      period: undefined,
                      branch: undefined,
                      account: undefined,
                    })
                  }
                >
                  Clear filters
                </button>
              )}
            </div>
          ) : (
            <>
              <EntryTable items={items} />
              {(search.after || list.data?.next_cursor) && (
                <nav aria-label="Pages" className="mt-4 flex flex-wrap gap-2">
                  {search.after && (
                    <button type="button" className="btn btn-outline" onClick={() => go({})}>
                      Newest entries
                    </button>
                  )}
                  {list.data?.next_cursor && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() =>
                        void navigate({
                          to: "/finance/journals",
                          search: { ...search, after: list.data.next_cursor ?? undefined },
                        })
                      }
                    >
                      Older entries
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

export function EntryStatusPill({ status }: { status: EntryStatus }) {
  return (
    <span className={clsx("chip px-2.5 py-0.5 text-xs", ENTRY_STATUS_TONE[status])}>
      {ENTRY_STATUS_LABEL[status]}
    </span>
  );
}

/** Columns the entry page also shows: hidden below laptop width so Status stays in view. */
const WIDE = "hidden lg:table-cell";

function EntryTable({ items }: { items: EntrySummary[] }) {
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line bg-white">
      <table className="w-full min-w-[40rem] border-collapse text-sm lg:min-w-[52rem]">
        <caption className="sr-only">Journal entries, newest first</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            <th scope="col" className={th}>
              Entry
            </th>
            <th scope="col" className={th}>
              Date
            </th>
            <th scope="col" className={th}>
              Journal
            </th>
            <th scope="col" className={clsx(th, WIDE)}>
              Source document
            </th>
            <th scope="col" className={th}>
              Customer / supplier
            </th>
            <th scope="col" className={clsx(th, WIDE)}>
              Branch
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Total (KES)
            </th>
            <th scope="col" className={th}>
              Status
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((e) => (
            <tr key={e.id} className="align-top hover:bg-brand-50/40">
              <td className="px-3 py-2.5 whitespace-nowrap">
                <Link
                  to="/finance/journals/$entryId"
                  params={{ entryId: e.id }}
                  className="font-semibold tabular-nums"
                >
                  {e.code}
                </Link>
              </td>
              <td className="px-3 py-2.5 whitespace-nowrap">{formatDate(e.entry_date)}</td>
              <td className="px-3 py-2.5">{e.journal_name}</td>
              <td className={clsx("px-3 py-2.5", WIDE)}>{sourceLabel(e)}</td>
              <td className="px-3 py-2.5">{partnerLabel(e)}</td>
              <td className={clsx("px-3 py-2.5", WIDE)}>{e.branch_name}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">{amount(e.total)}</td>
              <td className="px-3 py-2.5">
                <EntryStatusPill status={e.status} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
