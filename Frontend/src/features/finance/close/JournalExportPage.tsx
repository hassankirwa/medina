//! Finance → Month end → Journal export (plan `finance` phase 9; design A2): the month's
//! summary journals (debits and credits per journal and account, with the accounting package's
//! codes), each line opening its entries in Journals, downloaded as CSV or Excel. A month not
//! closed exports as a preview; the history keeps every file. Stock is not posted (BD-53): its
//! movement is totalled from stock records outside this summary.

import { Link, useNavigate } from "@tanstack/react-router";
import { Download, TriangleAlert } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { amount, monthLabel } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import {
  CLOSE_ERROR,
  PERIOD_STATUS_LABEL,
  PERIOD_STATUS_TONE,
  byJournal,
  type JournalSummary,
} from "./close";
import { useExportJournals, useExports, useJournalSummary, usePeriods } from "./closeApi";
import { CloseNav } from "./CloseNav";

export interface ExportSearch {
  /** `YYYY-MM`. */
  month?: string;
}

export function JournalExportPage({ month }: ExportSearch) {
  const navigate = useNavigate();
  const periods = usePeriods();
  // The latest closed month is the one the accountant wants; else the oldest open one.
  const chosen =
    month ?? periods.data?.find((p) => p.status === "closed")?.month ?? periods.data?.at(-1)?.month;
  const summary = useJournalSummary(chosen);
  return (
    <FinanceShell
      tab="close"
      crumbs={[{ label: "Month end", to: "/finance/close" }, { label: "Journal export" }]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <CloseNav current="export" />
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Journal export</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            The month's totals per journal and account, for the accounting package. Open a line to
            see its entries.
          </p>
        </header>
        {periods.isPending ? (
          <Loading />
        ) : periods.error ? (
          <ErrorNotice error={periods.error} friendly={CLOSE_ERROR} />
        ) : (
          <>
            <div className="glass flex flex-wrap items-end gap-4 px-5 py-4 sm:px-7">
              <SelectField
                label="Month"
                className="min-w-48"
                value={chosen ?? ""}
                options={periods.data.map((p) => ({
                  value: p.month,
                  label: `${monthLabel(p.month)} · ${PERIOD_STATUS_LABEL[p.status]}`,
                }))}
                onChange={(m) => void navigate({ to: "/finance/export", search: { month: m } })}
              />
              {chosen && <Downloads month={chosen} />}
            </div>
            {summary.isPending ? (
              <Loading />
            ) : summary.error ? (
              <ErrorNotice error={summary.error} friendly={CLOSE_ERROR} />
            ) : (
              <Summary summary={summary.data} />
            )}
            {chosen && <History month={chosen} />}
          </>
        )}
      </div>
    </FinanceShell>
  );
}

function Downloads({ month }: { month: string }) {
  const download = useExportJournals();
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap gap-2">
        {(["csv", "xlsx"] as const).map((format) => (
          <button
            key={format}
            type="button"
            className="btn btn-outline"
            disabled={download.isPending}
            onClick={() => download.mutate({ month, format })}
          >
            {download.isPending && download.variables?.format === format ? (
              <Spinner />
            ) : (
              <Download aria-hidden className="size-4" />
            )}{" "}
            {format === "csv" ? "Download CSV" : "Download Excel"}
          </button>
        ))}
      </div>
      {download.error && <ErrorNotice error={download.error} friendly={CLOSE_ERROR} />}
      {download.isSuccess && (
        <p role="status" className="text-sm text-success">
          Saved {download.data}.
        </p>
      )}
    </div>
  );
}

function Summary({ summary: s }: { summary: JournalSummary }) {
  const groups = byJournal(s.lines);
  return (
    <section
      aria-labelledby="summary-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-center gap-3">
        <h2 id="summary-heading" className="text-xl font-bold">
          {monthLabel(s.month)}
        </h2>
        <Pill tone={PERIOD_STATUS_TONE[s.period_status]}>
          {PERIOD_STATUS_LABEL[s.period_status]}
        </Pill>
        {s.period_status !== "closed" && (
          <span className="text-sm text-ink-subtle">
            Not closed: a file now is a preview, and the history says so.
          </span>
        )}
      </div>
      {(!s.mapping_approved || s.unmapped.length > 0) && (
        <p
          role="note"
          className="flex items-start gap-2 rounded-control bg-warning-50 px-3 py-2 text-sm text-warning"
        >
          <TriangleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
          <span>
            {!s.mapping_approved
              ? "No account mapping is approved yet: the package code column is empty."
              : `No package code for ${s.unmapped.join(", ")}.`}{" "}
            <Link to="/finance/settings/accounts">Map accounts</Link>
          </span>
        </p>
      )}
      {groups.length === 0 ? (
        <p className="text-sm text-ink-subtle">Nothing was posted in this month.</p>
      ) : (
        <div className="overflow-x-auto rounded-card border border-line bg-white">
          <table className="w-full min-w-[40rem] border-collapse text-sm">
            <caption className="sr-only">Summary journals for {monthLabel(s.month)}</caption>
            <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
              <tr className="text-left">
                <th scope="col" className="px-3 py-2">
                  Account
                </th>
                <th scope="col" className="px-3 py-2">
                  Package code
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Entries
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Debit
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Credit
                </th>
              </tr>
            </thead>
            {groups.map((g) => (
              <tbody key={g.journal_id} className="divide-y divide-line border-t border-line">
                <tr className="bg-slate-50">
                  <th scope="rowgroup" colSpan={3} className="px-3 py-2 text-left font-bold">
                    {g.journal_code} · {g.journal_name}
                  </th>
                  <td className="px-3 py-2 text-right font-semibold tabular-nums">
                    {amount(g.debit)}
                  </td>
                  <td className="px-3 py-2 text-right font-semibold tabular-nums">
                    {amount(g.credit)}
                  </td>
                </tr>
                {g.lines.map((l) => (
                  <tr key={l.account_id}>
                    <td className="px-3 py-2">
                      <Link
                        to="/finance/journals"
                        search={{ journal: l.journal_id, account: l.account_id, period: s.month }}
                        aria-label={`${g.journal_code} ${l.account_code} ${l.account_name}: open the entries`}
                      >
                        {l.account_code} {l.account_name}
                      </Link>
                    </td>
                    <td className="px-3 py-2 font-mono text-xs">
                      {l.package_code ?? <span className="text-warning">Not mapped</span>}
                    </td>
                    <td className="px-3 py-2 text-right tabular-nums">{l.entries}</td>
                    <td className="px-3 py-2 text-right tabular-nums">
                      {l.debit === "0.00" ? "" : amount(l.debit)}
                    </td>
                    <td className="px-3 py-2 text-right tabular-nums">
                      {l.credit === "0.00" ? "" : amount(l.credit)}
                    </td>
                  </tr>
                ))}
              </tbody>
            ))}
            <tfoot>
              <tr className="border-t-2 border-line font-bold">
                <th scope="row" colSpan={3} className="px-3 py-2 text-left">
                  Total
                </th>
                <td className="px-3 py-2 text-right tabular-nums">KES {amount(s.debits)}</td>
                <td className="px-3 py-2 text-right tabular-nums">KES {amount(s.credits)}</td>
              </tr>
            </tfoot>
          </table>
        </div>
      )}
      <p className="text-xs text-ink-subtle">
        Stock is not posted to the ledger: inventory movement and cost of sales are totalled from
        stock records.
      </p>
    </section>
  );
}

function History({ month }: { month: string }) {
  const exports = useExports(month);
  return (
    <section
      aria-labelledby="history-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="history-heading" className="text-xl font-bold">
        Export history
      </h2>
      {exports.isPending ? (
        <Loading />
      ) : exports.error ? (
        <ErrorNotice error={exports.error} friendly={CLOSE_ERROR} />
      ) : exports.data.length === 0 ? (
        <p className="text-sm text-ink-subtle">Not exported yet.</p>
      ) : (
        <ul className="divide-y divide-line rounded-card border border-line bg-white text-sm">
          {exports.data.map((x) => (
            <li key={x.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-2">
              <span className="font-semibold uppercase">{x.format}</span>
              <span>
                {x.exported_by_name} · {formatDateTime(x.exported_at)}
              </span>
              <span className="text-ink-subtle">
                {x.rows} {x.rows === 1 ? "row" : "rows"} · KES {amount(x.debits)}
              </span>
              {x.period_status !== "closed" && (
                <Pill tone="bg-warning-50 text-warning">Preview: month not closed</Pill>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
