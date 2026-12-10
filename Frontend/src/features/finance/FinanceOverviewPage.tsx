//! Finance → Overview (design F0; plan `finance` phase 2): the tiles that have data so far.
//! Receivables, payments, matching, bills and the close join it as their phases land; until
//! then they are listed as coming, so nobody looks for figures Medina does not keep yet.

import { Link, Navigate } from "@tanstack/react-router";
import { ArrowRight, BookOpen, CalendarRange, Clock, Wallet } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate, localToday } from "../products/stockLabels";
import { useEntries } from "./api";
import {
  FINANCE_ERROR,
  amount,
  financeAccess,
  monthLabel,
  monthOf,
  partnerLabel,
  sourceLabel,
} from "./finance";
import { FinanceShell } from "./FinanceShell";
import { paymentAccess, plus } from "./receipts/payments";
import { usePayments } from "./receipts/paymentsApi";

/** Payments not (fully) matched to an invoice: money finance still has to allocate. */
function OnAccountTile({ enabled }: { enabled: boolean }) {
  const on = usePayments({ status: "on_account", limit: 200 }, enabled);
  const part = usePayments({ status: "part_allocated", limit: 200 }, enabled);
  const items = [...(on.data?.items ?? []), ...(part.data?.items ?? [])];
  const pending = on.isPending || part.isPending;
  const error = on.error ?? part.error;
  return (
    <section aria-labelledby="on-account-heading" className="glass flex flex-col px-5 py-5">
      <h2 id="on-account-heading" className="flex items-center gap-2 text-lg font-bold">
        <Wallet aria-hidden className="size-5 text-brand-600" /> Payments on account
      </h2>
      {pending ? (
        <Loading />
      ) : error ? (
        <ErrorNotice error={error} className="mt-3" friendly={FINANCE_ERROR} />
      ) : (
        <p className="mt-3">
          <span className="text-3xl font-extrabold tabular-nums">
            KES {amount(plus(...items.map((p) => p.on_account)))}
          </span>{" "}
          <span className="text-ink-subtle">
            in {items.length} {items.length === 1 ? "payment" : "payments"} not matched to an
            invoice
          </span>
        </p>
      )}
      <Link
        to="/finance/payments"
        search={{ status: "on_account" }}
        className="mt-auto inline-flex items-center gap-1 pt-4 font-semibold"
      >
        Open payments <ArrowRight aria-hidden className="size-4" />
      </Link>
    </section>
  );
}

const COMING: Array<[string, string]> = [
  ["Invoices and credit notes", "Invoices from deliveries, credit notes and write-offs"],
  ["Matching", "M-Pesa and bank statement lines matched to invoices"],
  ["Collections", "Call lists, promises to pay and automatic holds"],
  ["Close", "Month-end checklist and the journal export to the accounting package"],
];

export function FinanceOverviewPage() {
  const me = useCurrentMe();
  const access = financeAccess(me);
  const today = localToday();
  const month = monthOf(today);
  const recent = useEntries({ limit: 5 }, access.read);
  const thisMonth = useEntries({ period: month, limit: 200 }, access.read);
  const monthCount = thisMonth.data?.items.length ?? 0;
  // A branch counter reaches only the counter screens.
  if (!access.read && paymentAccess(me).counterBranches.length > 0)
    return <Navigate to="/finance/counter" replace />;
  // A collector (telesales, supervisors) reaches only the collections worklist.
  if (!access.read && effectivePermissions(me).has("finance.collections"))
    return <Navigate to="/finance/collections" replace />;

  return (
    <FinanceShell tab="overview" crumbs={[{ label: "Overview" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Finance overview</h1>
          <p className="mt-1 text-ink-subtle">
            {formatDate(today)} · KES · from posted entries only
          </p>
        </header>

        <div className="grid gap-5 md:grid-cols-2">
          <section aria-labelledby="month-heading" className="glass flex flex-col px-5 py-5">
            <h2 id="month-heading" className="flex items-center gap-2 text-lg font-bold">
              <CalendarRange aria-hidden className="size-5 text-brand-600" /> {monthLabel(month)}
            </h2>
            {thisMonth.isPending ? (
              <Loading />
            ) : thisMonth.error ? (
              <ErrorNotice error={thisMonth.error} className="mt-3" friendly={FINANCE_ERROR} />
            ) : (
              <p className="mt-3">
                <span className="text-3xl font-extrabold tabular-nums">
                  {monthCount}
                  {thisMonth.data?.next_cursor ? "+" : ""}
                </span>{" "}
                <span className="text-ink-subtle">
                  {monthCount === 1 ? "entry posted" : "entries posted"} this month
                </span>
              </p>
            )}
            <Link
              to="/finance/journals"
              search={{ period: month }}
              className="mt-auto inline-flex items-center gap-1 pt-4 font-semibold"
            >
              Open list <ArrowRight aria-hidden className="size-4" />
            </Link>
          </section>

          <section aria-labelledby="recent-heading" className="glass flex flex-col px-5 py-5">
            <h2 id="recent-heading" className="flex items-center gap-2 text-lg font-bold">
              <BookOpen aria-hidden className="size-5 text-brand-600" /> Latest entries
            </h2>
            {recent.isPending ? (
              <Loading />
            ) : recent.error ? (
              <ErrorNotice error={recent.error} className="mt-3" friendly={FINANCE_ERROR} />
            ) : recent.data.items.length === 0 ? (
              <p className="mt-3 text-ink-subtle">
                No entries yet. They appear as documents are posted.
              </p>
            ) : (
              <ul className="mt-3 divide-y divide-line">
                {recent.data.items.map((e) => (
                  <li key={e.id} className="flex items-start justify-between gap-3 py-2">
                    <div className="min-w-0">
                      <Link
                        to="/finance/journals/$entryId"
                        params={{ entryId: e.id }}
                        className="font-semibold tabular-nums"
                      >
                        {e.code}
                      </Link>
                      <span className="block truncate text-sm text-ink-subtle">
                        {sourceLabel(e)} · {partnerLabel(e)}
                      </span>
                    </div>
                    <span className="shrink-0 text-right text-sm tabular-nums">
                      {amount(e.total)}
                      <span className="block text-xs text-ink-subtle">
                        {formatDate(e.entry_date)}
                      </span>
                    </span>
                  </li>
                ))}
              </ul>
            )}
            <Link
              to="/finance/journals"
              className="mt-auto inline-flex items-center gap-1 pt-4 font-semibold"
            >
              All entries <ArrowRight aria-hidden className="size-4" />
            </Link>
          </section>
        </div>

        <OnAccountTile enabled={access.read} />

        <section aria-labelledby="coming-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="coming-heading" className="flex items-center gap-2 text-lg font-bold">
            <Clock aria-hidden className="size-5 text-brand-600" /> Coming to Finance
          </h2>
          <ul className="mt-3 grid gap-3 sm:grid-cols-2">
            {COMING.map(([title, note]) => (
              <li
                key={title}
                className="rounded-control border border-dashed border-brand-200 bg-white/50 px-4 py-3 text-sm"
              >
                <p className="font-semibold text-ink">{title}</p>
                <p className="text-ink-subtle">{note}</p>
              </li>
            ))}
          </ul>
        </section>

        <p className="text-sm text-ink-subtle">
          Medina keeps double-entry records for receivables and payables. The general ledger stays
          in the accounting package, which will receive summary journals.
        </p>
      </div>
    </FinanceShell>
  );
}
