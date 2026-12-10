//! A customer statement to print or save as PDF (design F9 "PDF"; plan `finance` phase 5.4):
//! A4, outside the app frame, so only the statement prints.

import { Link } from "@tanstack/react-router";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useCurrentMe } from "../../me/MeContext";
import { NoAccess, Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { amount, financeAccess } from "../finance";
import { AGEING_BANDS, STATEMENT_ERROR, lineDetails, period, sideCell } from "./statement";
import { useStatement } from "./statementsApi";

export function StatementPrintPage({
  customerId,
  from: fromSearch,
  to: toSearch,
}: {
  customerId: string;
  from?: string;
  to?: string;
}) {
  const access = financeAccess(useCurrentMe());
  const { from, to } = period({ from: fromSearch, to: toSearch }, localToday());
  const statement = useStatement(customerId, from, to, access.read);
  if (!access.read) return <NoAccess what="Finance" />;
  const s = statement.data;
  const cell = "border-b border-gray-300 px-2 py-1";
  return (
    <main className="flex flex-col items-center gap-5 bg-surface p-6 print:bg-white print:p-0">
      <style>{"@page { size: A4; margin: 14mm; }"}</style>
      <div className="flex flex-wrap justify-center gap-2 print:hidden">
        <Link
          to="/finance/statements"
          search={{ customer: customerId, from, to }}
          className="btn btn-outline"
        >
          Back to the statement
        </Link>
        <button type="button" className="btn btn-primary" onClick={() => window.print()}>
          Print or save as PDF
        </button>
      </div>
      {statement.isPending ? (
        <Loading />
      ) : statement.error ? (
        <ErrorNotice error={statement.error} friendly={STATEMENT_ERROR} />
      ) : s ? (
        <article
          aria-label="Statement"
          className="w-[210mm] max-w-full bg-white px-10 py-8 text-[12px] text-black shadow-card print:w-full print:px-0 print:py-0 print:shadow-none"
        >
          <header className="flex justify-between gap-6 border-b-2 border-black pb-3">
            <div>
              <p className="text-lg font-bold">Medina Pharmaceuticals</p>
              <p>Statement of account</p>
            </div>
            <div className="text-right">
              <p className="font-bold">{s.customer.name}</p>
              <p>{s.customer.code}</p>
              <p>
                {formatDate(s.from)} – {formatDate(s.to)}
              </p>
            </div>
          </header>
          <table className="mt-4 w-full border-collapse">
            <thead>
              <tr className="text-left">
                <th className={cell}>Date</th>
                <th className={cell}>Details</th>
                <th className={`${cell} text-right`}>Debit</th>
                <th className={`${cell} text-right`}>Credit</th>
                <th className={`${cell} text-right`}>Balance</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td className={cell}>{formatDate(s.from)}</td>
                <td className={cell}>Opening balance</td>
                <td className={cell} />
                <td className={cell} />
                <td className={`${cell} text-right`}>{amount(s.opening_balance)}</td>
              </tr>
              {s.lines.map((l) => (
                <tr key={l.line_id}>
                  <td className={cell}>{formatDate(l.date)}</td>
                  <td className={cell}>{lineDetails(l)}</td>
                  <td className={`${cell} text-right`}>{sideCell(l.debit)}</td>
                  <td className={`${cell} text-right`}>{sideCell(l.credit)}</td>
                  <td className={`${cell} text-right`}>{amount(l.balance)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <p className="mt-3 text-right text-sm font-bold">
            Closing balance KES {amount(s.closing_balance)}
          </p>
          <table className="mt-5 w-full border-collapse">
            <caption className="text-left font-bold">Ageing at {formatDate(s.to)}</caption>
            <thead>
              <tr>
                {AGEING_BANDS.map(([b, label]) => (
                  <th key={b} className={`${cell} text-right`}>
                    {label}
                  </th>
                ))}
                <th className={`${cell} text-right`}>Unmatched</th>
                <th className={`${cell} text-right`}>Total due</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                {AGEING_BANDS.map(([b]) => (
                  <td key={b} className={`${cell} text-right`}>
                    {amount(s.ageing[b])}
                  </td>
                ))}
                <td className={`${cell} text-right`}>−{amount(s.ageing.unallocated)}</td>
                <td className={`${cell} text-right font-bold`}>{amount(s.ageing.total_due)}</td>
              </tr>
            </tbody>
          </table>
          <p className="mt-6 text-[10px]">
            Built from posted entries on {formatDate(localToday())}. Please quote the invoice
            numbers with your payment.
          </p>
        </article>
      ) : null}
    </main>
  );
}
