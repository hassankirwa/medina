//! Pieces the statement screens share (designs F9, F9p, F9a): the account activity with a
//! running balance (a table from tablet up, a list on a phone), the ageing strip, and the open
//! invoices and unmatched payments.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { amount } from "../finance";
import { sign } from "../payables/runs";
import { formatDate } from "../../products/stockLabels";
import {
  AGEING_BANDS,
  KIND_LABEL,
  lineDetails,
  overdueOf,
  sideCell,
  type AccountLine,
  type Statement,
} from "./statement";

const num = "px-3 py-2 text-right tabular-nums whitespace-nowrap";

/** The period's lines with the balance after each, between the opening and closing rows. */
export function ActivityTable({ statement: s }: { statement: Statement }) {
  return (
    <>
      <div className="hidden overflow-x-auto rounded-control border border-line bg-white sm:block">
        <table className="w-full min-w-[44rem] border-collapse text-sm">
          <caption className="sr-only">Account activity</caption>
          <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
            <tr>
              <th scope="col" className="px-3 py-2 text-left">
                Date
              </th>
              <th scope="col" className="px-3 py-2 text-left">
                Details
              </th>
              <th scope="col" className={num}>
                Invoices
              </th>
              <th scope="col" className={num}>
                Payments
              </th>
              <th scope="col" className={num}>
                Credits
              </th>
              <th scope="col" className={num}>
                Balance
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            <tr className="bg-white/40">
              <td className="px-3 py-2 whitespace-nowrap">{formatDate(s.from)}</td>
              <td className="px-3 py-2 font-semibold">Opening balance</td>
              <td />
              <td />
              <td />
              <td className={clsx(num, "font-semibold")}>{amount(s.opening_balance)}</td>
            </tr>
            {s.lines.map((l) => {
              const payment = l.kind === "payment";
              return (
                <tr key={l.line_id}>
                  <td className="px-3 py-2 whitespace-nowrap">{formatDate(l.date)}</td>
                  <td className="px-3 py-2">
                    <Link
                      to="/finance/journals/$entryId"
                      params={{ entryId: l.entry_id }}
                      className="font-semibold"
                    >
                      {KIND_LABEL[l.kind] ?? "Entry"} {l.document}
                    </Link>
                    {l.detail && <span className="text-ink-subtle"> · {l.detail}</span>}
                  </td>
                  <td className={num}>{sideCell(l.debit)}</td>
                  <td className={num}>{payment ? sideCell(l.credit) : ""}</td>
                  <td className={num}>{payment ? "" : sideCell(l.credit)}</td>
                  <td className={clsx(num, "font-semibold")}>{amount(l.balance)}</td>
                </tr>
              );
            })}
            {s.lines.length === 0 && (
              <tr>
                <td colSpan={6} className="px-3 py-3 text-ink-subtle">
                  Nothing was posted in this period.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      <ul aria-label="Account activity" className="flex flex-col divide-y divide-line sm:hidden">
        {s.lines.map((l) => (
          <li key={l.line_id} className="flex items-start justify-between gap-3 py-2">
            <div className="min-w-0">
              <p className="text-xs text-ink-subtle">{formatDate(l.date)}</p>
              <p className="truncate font-semibold">
                {KIND_LABEL[l.kind] ?? "Entry"} {l.document}
              </p>
              <p className="text-xs text-ink-subtle tabular-nums">
                {sign(l.debit) > 0 ? `+${amount(l.debit)}` : `−${amount(l.credit)}`}
              </p>
            </div>
            <p className="shrink-0 font-semibold tabular-nums">{amount(l.balance)}</p>
          </li>
        ))}
        {s.lines.length === 0 && (
          <li className="py-2 text-ink-subtle">Nothing was posted in this period.</li>
        )}
      </ul>
    </>
  );
}

/** Opening and closing side by side (the phone design's header). */
export function Balances({ statement: s }: { statement: Statement }) {
  return (
    <dl className="grid grid-cols-2 gap-3">
      <div className="rounded-control bg-white/60 px-4 py-3">
        <dt className="text-xs font-semibold text-ink-subtle">Opening</dt>
        <dd className="text-lg font-bold tabular-nums">{amount(s.opening_balance)}</dd>
      </div>
      <div className="rounded-control bg-brand-50 px-4 py-3">
        <dt className="text-xs font-semibold text-ink-subtle">Closing</dt>
        <dd className="text-lg font-extrabold tabular-nums">KES {amount(s.closing_balance)}</dd>
      </div>
    </dl>
  );
}

/** What is open on the last day: the bands, the payments not yet matched, the total due. */
export function AgeingStrip({ statement: s }: { statement: Statement }) {
  const a = s.ageing;
  return (
    <section aria-labelledby="statement-ageing" className="flex flex-col gap-2">
      <h3 id="statement-ageing" className="font-bold">
        Ageing at {formatDate(s.to)}
      </h3>
      <dl className="hidden grid-cols-7 overflow-hidden rounded-control border border-line bg-white text-sm sm:grid">
        {AGEING_BANDS.map(([band, label]) => (
          <div key={band} className="border-r border-line px-3 py-2">
            <dt className="text-xs font-semibold text-ink-subtle">{label}</dt>
            <dd className="tabular-nums">{amount(a[band])}</dd>
          </div>
        ))}
        <div className="border-r border-line px-3 py-2">
          <dt className="text-xs font-semibold text-ink-subtle">Unmatched</dt>
          <dd className="tabular-nums">
            {sign(a.unallocated) > 0 ? `−${amount(a.unallocated)}` : "0.00"}
          </dd>
        </div>
        <div className="bg-brand-50 px-3 py-2">
          <dt className="text-xs font-semibold text-ink-subtle">Total due</dt>
          <dd className="font-bold tabular-nums">{amount(a.total_due)}</dd>
        </div>
      </dl>
      <dl className="grid grid-cols-3 gap-2 text-sm sm:hidden">
        <div>
          <dt className="text-xs font-semibold text-ink-subtle">Not due</dt>
          <dd className="tabular-nums">{amount(a.not_due)}</dd>
        </div>
        <div>
          <dt className="text-xs font-semibold text-ink-subtle">Overdue</dt>
          <dd className="tabular-nums">{amount(overdueOf(a))}</dd>
        </div>
        <div>
          <dt className="text-xs font-semibold text-ink-subtle">On account</dt>
          <dd className="tabular-nums">
            {sign(a.unallocated) > 0 ? `−${amount(a.unallocated)}` : "0.00"}
          </dd>
        </div>
      </dl>
    </section>
  );
}

/** Invoices still owed, oldest due first. */
export function OpenInvoices({ items, today }: { items: AccountLine[]; today: string }) {
  return (
    <section aria-labelledby="open-invoices" className="flex flex-col gap-2">
      <h3 id="open-invoices" className="font-bold">
        Open invoices
      </h3>
      {items.length === 0 ? (
        <p className="text-sm text-ink-subtle">No invoice is owed.</p>
      ) : (
        <table className="w-full border-collapse text-sm">
          <caption className="sr-only">Open invoices</caption>
          <thead className="text-xs font-semibold text-ink-subtle">
            <tr>
              <th scope="col" className="py-1 text-left">
                Open invoice
              </th>
              <th scope="col" className="py-1 text-left">
                Due
              </th>
              <th scope="col" className="py-1 text-right">
                Balance due
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {items.map((i) => {
              const late = i.due_date != null && i.due_date < today;
              return (
                <tr key={i.line_id}>
                  <td className="py-1.5 font-semibold">{i.document}</td>
                  <td className={clsx("py-1.5", late && "font-semibold text-danger")}>
                    {i.due_date ? formatDate(i.due_date) : "—"}
                  </td>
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

/** Payments and credits not yet matched to an invoice. */
export function Unmatched({ items }: { items: AccountLine[] }) {
  return (
    <section aria-labelledby="unmatched-items" className="flex flex-col gap-2">
      <h3 id="unmatched-items" className="font-bold">
        Unmatched payments and credit notes
      </h3>
      {items.length === 0 ? (
        <p className="text-sm text-ink-subtle">Every payment is matched to an invoice.</p>
      ) : (
        <ul className="divide-y divide-line text-sm">
          {items.map((i) => (
            <li
              key={i.line_id}
              className="flex flex-wrap items-center justify-between gap-2 py-1.5"
            >
              <span className="min-w-0">
                <span className="font-semibold">{lineDetails(i)}</span>
                <span className="text-ink-subtle"> · {formatDate(i.date)}</span>
              </span>
              <span className="flex items-center gap-3">
                <span className="tabular-nums">{amount(i.balance_due)}</span>
                {i.kind === "payment" && (
                  <Link
                    to="/finance/payments"
                    search={{ search: i.document }}
                    className="btn btn-outline min-h-9 px-3 py-1"
                  >
                    Match…
                  </Link>
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
