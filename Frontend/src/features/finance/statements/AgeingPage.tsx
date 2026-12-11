//! Finance → Credit control → Receivables ageing (design F10, replacing CR1's recorded bands;
//! plan `finance` phase 5.4): what each customer owes from posted invoices' balance due after
//! matching, by days past due today; filters by branch, over the limit and overdue; any amount
//! opens the invoices behind it. Exports to a spreadsheet (CSV, opens in Excel).

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Download, Send } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField } from "../../../components/Form";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { saveFile } from "../../products/pricingApi";
import { formatDate, localToday } from "../../products/stockLabels";
import { STATUS_LABEL, STATUS_TONE } from "../../customers/labels";
import type { CustomerStatus } from "../../customers/api";
import { amount, financeAccess } from "../finance";
import { CreditNav } from "../credit/CreditNav";
import { FinanceShell } from "../FinanceShell";
import { ageingTotals, sign } from "../payables/runs";
import {
  AGEING_BANDS,
  STATEMENT_ERROR,
  bandLabel,
  bandOf,
  daysBetween,
  filterRows,
  isBand,
  type AgeingBand,
  type ReceivablesRow,
} from "./statement";
import { useReceivablesAgeing, useStatement } from "./statementsApi";

export interface ReceivablesSearch {
  branch?: string;
  over_limit?: boolean;
  overdue?: boolean;
  customer?: string;
  band?: string;
}

const cell = (v: string) => (sign(v) === 0 ? "—" : amount(v));
const num = "px-3 py-2 text-right tabular-nums whitespace-nowrap";

function csv(rows: ReceivablesRow[]): string {
  const q = (v: string | number | null | undefined) => {
    const t = v == null ? "" : String(v);
    return /[",\n]/.test(t) ? `"${t.replace(/"/g, '""')}"` : t;
  };
  const head = [
    "Customer code",
    "Customer",
    "Branch",
    "Status",
    "Limit",
    ...AGEING_BANDS.map(([, l]) => l),
    "Unmatched",
    "Balance",
    "Avg days to pay",
    "Last payment date",
    "Last payment",
  ];
  const body = rows.map((r) =>
    [
      r.customer_code,
      r.customer_name,
      r.home_branch_name,
      r.status,
      r.credit_limit,
      ...AGEING_BANDS.map(([b]) => r[b]),
      r.unallocated,
      r.balance,
      r.average_days_to_pay,
      r.last_payment_date,
      r.last_payment_amount,
    ]
      .map(q)
      .join(","),
  );
  return [head.map(q).join(","), ...body].join("\n");
}

export function AgeingPage(search: ReceivablesSearch) {
  const access = financeAccess(useCurrentMe());
  const navigate = useNavigate();
  const today = localToday();
  const ageing = useReceivablesAgeing(undefined, access.read);
  const all = ageing.data?.rows ?? [];
  const branches = [
    ...new Map(
      all
        .filter((r) => r.home_branch_id)
        .map((r) => [r.home_branch_id!, r.home_branch_name ?? r.home_branch_id!]),
    ),
  ];
  const rows = filterRows(
    all.filter((r) => !search.branch || r.home_branch_id === search.branch),
    { overLimit: search.over_limit, overdue: search.overdue },
  );
  const totals = ageingTotals(rows);
  const go = (next: ReceivablesSearch) =>
    void navigate({ to: "/finance/ageing", search: { ...search, ...next }, replace: true });
  const drill = rows.find((r) => r.customer_id === search.customer);
  const band = isBand(search.band) ? search.band : undefined;

  return (
    <FinanceShell tab="credit" crumbs={[{ label: "Receivables ageing" }]}>
      <div className="mx-auto flex max-w-7xl flex-col gap-5">
        <CreditNav active="ageing" />
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Receivables ageing
            </h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Ages come from posted invoices&apos; balance due (after matching) ·{" "}
              {formatDate(ageing.data?.as_of ?? today)}
            </p>
          </div>
          <div className="flex flex-wrap gap-2">
            <Link to="/finance/statements/runs" className="btn btn-outline">
              <Send aria-hidden className="size-4" /> Statement runs
            </Link>
            <button
              type="button"
              className="btn btn-outline"
              disabled={rows.length === 0}
              onClick={() =>
                saveFile(
                  new Blob([csv(rows)], { type: "text/csv" }),
                  `receivables-ageing-${ageing.data?.as_of ?? today}.csv`,
                )
              }
            >
              <Download aria-hidden className="size-4" /> Export to Excel
            </button>
          </div>
        </header>

        <section
          aria-labelledby="receivables-heading"
          className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
        >
          <h2 id="receivables-heading" className="sr-only">
            Customers by age
          </h2>
          <div className="flex flex-wrap items-end gap-4">
            <SelectField
              label="Branch"
              className="w-56"
              value={search.branch ?? ""}
              placeholder="All branches"
              options={branches.map(([value, label]) => ({ value, label }))}
              onChange={(v) => go({ branch: v || undefined, customer: undefined })}
            />
            <label className="flex min-h-11 items-center gap-2">
              <input
                type="checkbox"
                className="size-4"
                checked={!!search.over_limit}
                onChange={(e) => go({ over_limit: e.target.checked || undefined })}
              />
              Over limit
            </label>
            <label className="flex min-h-11 items-center gap-2">
              <input
                type="checkbox"
                className="size-4"
                checked={!!search.overdue}
                onChange={(e) => go({ overdue: e.target.checked || undefined })}
              />
              Overdue only
            </label>
          </div>
          {ageing.isPending ? (
            <Loading />
          ) : ageing.error ? (
            <ErrorNotice error={ageing.error} friendly={STATEMENT_ERROR} />
          ) : rows.length === 0 ? (
            <p>
              {all.length === 0
                ? "No customer owes anything on posted invoices."
                : "No customer matches these filters."}
            </p>
          ) : (
            <>
              <p className="text-sm text-ink-subtle">Choose any amount to see its invoices.</p>
              <div className="overflow-x-auto rounded-control border border-line">
                <table className="w-full min-w-[64rem] border-collapse text-sm">
                  <caption className="sr-only">Receivables by age</caption>
                  <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                    <tr>
                      <th scope="col" className="px-3 py-2 text-left">
                        Customer
                      </th>
                      <th scope="col" className={num}>
                        Limit
                      </th>
                      {AGEING_BANDS.map(([b, label]) => (
                        <th key={b} scope="col" className={num}>
                          {label}
                        </th>
                      ))}
                      <th scope="col" className={num}>
                        Unmatched
                      </th>
                      <th scope="col" className={num}>
                        Balance
                      </th>
                      <th scope="col" className={num}>
                        Avg days to pay
                      </th>
                      <th scope="col" className="px-3 py-2 text-left">
                        Last payment
                      </th>
                      <th scope="col" className="px-3 py-2 text-left">
                        Status
                      </th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-line">
                    {rows.map((r) => (
                      <tr
                        key={r.customer_id}
                        className={clsx(r.customer_id === search.customer && "bg-brand-50/50")}
                      >
                        <th scope="row" className="px-3 py-2 text-left font-normal">
                          <Link
                            to="/customers/$customerId"
                            params={{ customerId: r.customer_id }}
                            search={{ tab: "account" }}
                            className="font-semibold"
                          >
                            {r.customer_name}
                          </Link>
                          <span className="block text-xs text-ink-subtle">
                            {r.customer_code}
                            {r.home_branch_name ? ` · ${r.home_branch_name}` : ""}
                          </span>
                          <Link
                            to="/finance/credit/$customerId"
                            params={{ customerId: r.customer_id }}
                            className="text-xs font-semibold"
                            aria-label={`Credit profile of ${r.customer_name}`}
                          >
                            Credit profile
                          </Link>
                        </th>
                        <td className={num}>{r.credit_limit ? amount(r.credit_limit) : "Cash"}</td>
                        {AGEING_BANDS.map(([b, label]) => (
                          <td key={b} className={num}>
                            {sign(r[b]) === 0 ? (
                              "—"
                            ) : (
                              <button
                                type="button"
                                className="font-semibold text-brand-700 underline-offset-2 hover:underline"
                                aria-label={`${r.customer_name}, ${label}: ${amount(r[b])}`}
                                onClick={() => go({ customer: r.customer_id, band: b })}
                              >
                                {amount(r[b])}
                              </button>
                            )}
                          </td>
                        ))}
                        <td className={num}>
                          {sign(r.unallocated) === 0 ? "—" : `−${amount(r.unallocated)}`}
                        </td>
                        <td className={clsx(num, "font-bold")}>
                          <button
                            type="button"
                            className="underline-offset-2 hover:underline"
                            aria-label={`${r.customer_name}, every open invoice`}
                            onClick={() => go({ customer: r.customer_id, band: undefined })}
                          >
                            {amount(r.balance)}
                          </button>
                        </td>
                        <td className={num}>{r.average_days_to_pay ?? "—"}</td>
                        <td className="px-3 py-2 whitespace-nowrap">
                          {r.last_payment_date
                            ? `${formatDate(r.last_payment_date)} · ${amount(r.last_payment_amount)}`
                            : "—"}
                        </td>
                        <td className="px-3 py-2">
                          <span
                            className={clsx("chip", STATUS_TONE[r.status as CustomerStatus] ?? "")}
                          >
                            {STATUS_LABEL[r.status as CustomerStatus] ?? r.status}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                  <tfoot className="border-t-2 border-line font-bold">
                    <tr>
                      <th scope="row" className="px-3 py-2 text-left">
                        Total
                      </th>
                      <td />
                      {AGEING_BANDS.map(([b]) => (
                        <td key={b} className={num}>
                          {cell(totals[b])}
                        </td>
                      ))}
                      <td className={num}>
                        {sign(totals.unallocated) === 0 ? "—" : `−${amount(totals.unallocated)}`}
                      </td>
                      <td className={num}>{amount(totals.balance)}</td>
                      <td colSpan={3} />
                    </tr>
                  </tfoot>
                </table>
              </div>
            </>
          )}
        </section>

        {drill && <DrillDown row={drill} band={band} today={ageing.data?.as_of ?? today} />}
      </div>
    </FinanceShell>
  );
}

/** The open invoices behind an amount, from the customer's statement. */
function DrillDown({
  row,
  band,
  today,
}: {
  row: ReceivablesRow;
  band: AgeingBand | undefined;
  today: string;
}) {
  const statement = useStatement(row.customer_id, today, today);
  const items = (statement.data?.open_invoices ?? []).filter(
    (i) => !band || bandOf(i, today) === band,
  );
  return (
    <section
      aria-labelledby="drill-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 id="drill-heading" className="text-xl font-bold">
          {row.customer_name} · {band ? `${bandLabel(band)} days` : "every open invoice"}
        </h2>
        <Link
          to="/finance/statements"
          search={{ customer: row.customer_id }}
          className="btn btn-outline"
        >
          Statement
        </Link>
      </div>
      {statement.isPending ? (
        <Loading />
      ) : statement.error ? (
        <ErrorNotice error={statement.error} friendly={STATEMENT_ERROR} />
      ) : items.length === 0 ? (
        <p>No open invoice here.</p>
      ) : (
        <table className="w-full border-collapse text-sm">
          <caption className="sr-only">Open invoices</caption>
          <thead className="text-xs font-semibold text-ink-subtle">
            <tr>
              <th scope="col" className="py-1 text-left">
                Invoice
              </th>
              <th scope="col" className="py-1 text-left">
                Date
              </th>
              <th scope="col" className="py-1 text-left">
                Due
              </th>
              <th scope="col" className="py-1 text-right">
                Days overdue
              </th>
              <th scope="col" className="py-1 text-right">
                Balance
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {items.map((i) => {
              const late = daysBetween(i.due_date ?? i.date, today);
              return (
                <tr key={i.line_id}>
                  <td className="py-1.5 font-semibold">{i.document}</td>
                  <td className="py-1.5">{formatDate(i.date)}</td>
                  <td className="py-1.5">{i.due_date ? formatDate(i.due_date) : "—"}</td>
                  <td className="py-1.5 text-right tabular-nums">{late > 0 ? late : "—"}</td>
                  <td className="py-1.5 text-right tabular-nums">{amount(i.balance_due)}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </section>
  );
}
