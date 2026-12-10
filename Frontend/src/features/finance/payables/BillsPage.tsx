//! Finance → Bills (design P1; plan `finance` phase 4.2): supplier bills newest first, with the
//! supplier's invoice number, order and receipt, dates, amount, match and status. Filters
//! (search, supplier, status, due this week, exceptions) live in the URL.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { FilePlus2, ReceiptText, Search } from "lucide-react";
import { PayablesNav } from "./PayablesNav";
import { Pill } from "./Pill";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { inputClass } from "../../../components/Form";
import { useCurrentMe } from "../../me/MeContext";
import { useSuppliers } from "../../procurement/api";
import { orderNumber, receiptNumber } from "../../procurement/labels";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { useBills, type BillStatus, type BillSummary } from "./api";
import {
  BILL_ERROR,
  BILL_STATUSES,
  BILL_STATUS_LABEL,
  BILL_STATUS_TONE,
  MATCH_LABEL,
  MATCH_TONE,
  billAccess,
  billLabel,
  endOfWeek,
} from "./bills";

export interface BillsSearch {
  q?: string;
  supplier?: string;
  status?: BillStatus;
  /** Posted bills still owed, due by the end of this week. */
  due?: "week";
  /** Bills with a line to decide, held or disputed. */
  exceptions?: boolean;
  after?: string;
}

const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function BillsPage(search: BillsSearch) {
  const access = billAccess(useCurrentMe());
  const navigate = useNavigate();
  const list = useBills(
    {
      q: search.q?.trim() || undefined,
      supplier_id: search.supplier,
      status: search.status,
      due_by: search.due === "week" ? endOfWeek(localToday()) : undefined,
      exceptions: search.exceptions,
      after: search.after,
    },
    access.read,
  );
  const suppliers = useSuppliers({ limit: 200 }, access.read);
  const go = (next: BillsSearch) =>
    void navigate({
      to: "/finance/bills",
      search: { ...search, after: undefined, ...next },
      replace: true,
    });
  const items = list.data?.items ?? [];
  const filtered = !!(
    search.q ||
    search.supplier ||
    search.status ||
    search.due ||
    search.exceptions
  );

  return (
    <FinanceShell tab="bills" crumbs={[{ label: "Bills" }]}>
      <div className="flex min-w-0 flex-col gap-5">
        <PayablesNav current="bills" />
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Supplier bills</h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Each bill is matched to its order and goods receipt on quantity and price. A
              difference needs a decision before the bill posts to Purchases.
            </p>
          </div>
          {access.manage && (
            <Link to="/finance/bills/new" className="btn btn-primary">
              <FilePlus2 aria-hidden className="size-5" /> Enter a bill
            </Link>
          )}
        </header>

        <form
          role="search"
          aria-label="Bill filters"
          className="flex flex-wrap items-center gap-2.5"
          onSubmit={(e) => e.preventDefault()}
        >
          <label className="relative min-w-0 flex-[1_1_16rem]">
            <span className="sr-only">Invoice number, bill number or supplier</span>
            <Search
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
            />
            <input
              type="search"
              className={`${inputClass} pl-9`}
              placeholder="Invoice, bill or supplier"
              maxLength={100}
              value={search.q ?? ""}
              onChange={(e) => go({ q: e.target.value || undefined })}
            />
          </label>
          <select
            aria-label="Supplier"
            className={select}
            value={search.supplier ?? ""}
            onChange={(e) => go({ supplier: e.target.value || undefined })}
          >
            <option value="">All suppliers</option>
            {(suppliers.data?.items ?? []).map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>
          <select
            aria-label="Status"
            className={select}
            value={search.status ?? ""}
            onChange={(e) =>
              go({ status: (e.target.value || undefined) as BillStatus | undefined })
            }
          >
            <option value="">All statuses</option>
            {BILL_STATUSES.map((s) => (
              <option key={s} value={s}>
                {BILL_STATUS_LABEL[s]}
              </option>
            ))}
          </select>
          <label className="flex min-h-11 items-center gap-2 font-medium">
            <input
              type="checkbox"
              className="size-5"
              checked={search.due === "week"}
              onChange={(e) => go({ due: e.target.checked ? "week" : undefined })}
            />
            Due this week
          </label>
          <label className="flex min-h-11 items-center gap-2 font-medium">
            <input
              type="checkbox"
              className="size-5"
              checked={!!search.exceptions}
              onChange={(e) => go({ exceptions: e.target.checked || undefined })}
            />
            Exceptions
          </label>
        </form>

        <section aria-labelledby="bills-heading" className="min-w-0">
          <h2 id="bills-heading" className="flex items-center gap-2 text-xl font-bold">
            <ReceiptText aria-hidden className="size-5 text-brand-600" /> Bills
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={BILL_ERROR} />
          ) : items.length === 0 ? (
            <div className="mt-3 space-y-2">
              <p>
                {filtered
                  ? "No bills match these filters."
                  : "No bills yet. Enter one from a posted goods receipt."}
              </p>
              {filtered && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() =>
                    go({
                      q: undefined,
                      supplier: undefined,
                      status: undefined,
                      due: undefined,
                      exceptions: undefined,
                    })
                  }
                >
                  Clear filters
                </button>
              )}
            </div>
          ) : (
            <>
              <BillTable items={items} />
              {(search.after || list.data?.next_cursor) && (
                <nav aria-label="Pages" className="mt-4 flex flex-wrap gap-2">
                  {search.after && (
                    <button type="button" className="btn btn-outline" onClick={() => go({})}>
                      Newest bills
                    </button>
                  )}
                  {list.data?.next_cursor && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() =>
                        void navigate({
                          to: "/finance/bills",
                          search: { ...search, after: list.data.next_cursor ?? undefined },
                        })
                      }
                    >
                      Older bills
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

/** Columns the bill page also shows: hidden below laptop width so Status stays in view. */
const WIDE = "hidden lg:table-cell";

function BillTable({ items }: { items: BillSummary[] }) {
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line bg-white">
      <table className="w-full min-w-[44rem] border-collapse text-sm lg:min-w-[60rem]">
        <caption className="sr-only">Supplier bills, newest first</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            {["Bill", "Supplier", "Supplier invoice", "Order / receipt", "Date", "Due"].map((h) => (
              <th
                key={h}
                scope="col"
                className={clsx(
                  th,
                  (h === "Supplier invoice" || h === "Order / receipt" || h === "Date") && WIDE,
                )}
              >
                {h}
              </th>
            ))}
            <th scope="col" className={clsx(th, "text-right")}>
              Amount (KES)
            </th>
            <th scope="col" className={th}>
              Match
            </th>
            <th scope="col" className={th}>
              Status
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((b) => (
            <tr key={b.id} className="align-top hover:bg-brand-50/40">
              <td className="px-3 py-2.5 whitespace-nowrap">
                <Link
                  to="/finance/bills/$billId"
                  params={{ billId: b.id }}
                  className="font-semibold tabular-nums"
                >
                  {billLabel(b)}
                </Link>
              </td>
              <td className="px-3 py-2.5">
                {b.supplier_name}
                <span className="block text-xs text-ink-subtle lg:hidden">
                  {b.supplier_invoice}
                </span>
              </td>
              <td className={clsx("px-3 py-2.5 whitespace-nowrap", WIDE)}>{b.supplier_invoice}</td>
              <td className={clsx("px-3 py-2.5 text-ink-subtle", WIDE)}>
                {b.order_numbers.map(orderNumber).join(", ")}
                <br />
                {b.receipt_numbers.map(receiptNumber).join(", ")}
              </td>
              <td className={clsx("px-3 py-2.5 whitespace-nowrap", WIDE)}>
                {formatDate(b.bill_date)}
              </td>
              <td className="px-3 py-2.5 whitespace-nowrap">{formatDate(b.due_date)}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">
                {amount(b.total)}
                {b.balance_due != null && b.balance_due !== b.total && (
                  <span className="block text-xs text-ink-subtle">
                    {amount(b.balance_due)} owed
                  </span>
                )}
              </td>
              <td className="px-3 py-2.5">
                <Pill tone={MATCH_TONE[b.match_status]}>{MATCH_LABEL[b.match_status]}</Pill>
              </td>
              <td className="px-3 py-2.5">
                <Pill tone={BILL_STATUS_TONE[b.status]}>{BILL_STATUS_LABEL[b.status]}</Pill>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
