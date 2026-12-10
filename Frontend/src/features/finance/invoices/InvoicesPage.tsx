//! Finance → Invoices (designs F2, F2p; plan `finance` phase 7.7): sales invoices newest first
//! with their customer, order, dates, total, what is still due and status. Filters (search,
//! status, site, customer, dates) live in the URL. On a phone the list is cards and read-only.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ReceiptText, Search } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { inputClass } from "../../../components/Form";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { InvoicesNav } from "./InvoicesNav";
import {
  INVOICE_ERROR,
  INVOICE_STATUSES,
  INVOICE_STATUS_LABEL,
  INVOICE_STATUS_TONE,
  invoiceAccess,
  invoiceLabel,
  orderRef,
  paymentState,
  type InvoiceStatus,
  type InvoiceSummary,
} from "./invoices";
import { useInvoices } from "./invoicesApi";

export interface InvoicesSearch {
  q?: string;
  status?: InvoiceStatus;
  site?: string;
  customer?: string;
  from?: string;
  to?: string;
  after?: string;
}

const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function InvoicesPage(search: InvoicesSearch) {
  const me = useCurrentMe();
  const access = invoiceAccess(me);
  const navigate = useNavigate();
  const list = useInvoices(
    {
      q: search.q?.trim() || undefined,
      status: search.status,
      site_id: search.site,
      customer_id: search.customer,
      from: search.from,
      to: search.to,
      after: search.after,
    },
    access.read,
  );
  const go = (next: InvoicesSearch) =>
    void navigate({
      to: "/finance/invoices",
      search: { ...search, after: undefined, ...next },
      replace: true,
    });
  const items = list.data?.items ?? [];
  const filtered = !!(
    search.q ||
    search.status ||
    search.site ||
    search.customer ||
    search.from ||
    search.to
  );

  return (
    <FinanceShell tab="invoices" crumbs={[{ label: "Invoices" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <InvoicesNav current="invoices" />
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Invoices</h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Sales invoices from deliveries. A draft changes nothing until it is issued; an issued
              invoice is on the customer&apos;s account and is corrected by a credit note.
            </p>
          </div>
          {access.manage && (
            <Link to="/finance/invoices/ready" className="btn btn-primary max-sm:hidden">
              Ready to invoice
            </Link>
          )}
        </header>

        <form
          role="search"
          aria-label="Invoice filters"
          className="flex flex-wrap items-center gap-2.5"
          onSubmit={(e) => e.preventDefault()}
        >
          <label className="relative min-w-0 flex-[1_1_16rem]">
            <span className="sr-only">Invoice number, order number or customer</span>
            <Search
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
            />
            <input
              type="search"
              className={`${inputClass} pl-9`}
              placeholder="INV, SO or customer"
              maxLength={100}
              value={search.q ?? ""}
              onChange={(e) => go({ q: e.target.value || undefined })}
            />
          </label>
          <select
            aria-label="Status"
            className={select}
            value={search.status ?? ""}
            onChange={(e) =>
              go({ status: (e.target.value || undefined) as InvoiceStatus | undefined })
            }
          >
            <option value="">All statuses</option>
            {INVOICE_STATUSES.map((s) => (
              <option key={s} value={s}>
                {INVOICE_STATUS_LABEL[s]}
              </option>
            ))}
          </select>
          <select
            aria-label="Site"
            className={select}
            value={search.site ?? ""}
            onChange={(e) => go({ site: e.target.value || undefined })}
          >
            <option value="">All sites</option>
            {me.branches.map((b) => (
              <option key={b.branch.id} value={b.branch.id}>
                {b.branch.name}
              </option>
            ))}
          </select>
          <label className="flex items-center gap-2 text-sm font-medium max-sm:hidden">
            From
            <input
              type="date"
              className={clsx(inputClass, "w-auto")}
              value={search.from ?? ""}
              onChange={(e) => go({ from: e.target.value || undefined })}
            />
          </label>
          <label className="flex items-center gap-2 text-sm font-medium max-sm:hidden">
            to
            <input
              type="date"
              className={clsx(inputClass, "w-auto")}
              value={search.to ?? ""}
              onChange={(e) => go({ to: e.target.value || undefined })}
            />
          </label>
        </form>
        {search.customer && items[0] && (
          <p className="text-sm">
            Showing <strong>{items[0].customer_name}</strong> only.{" "}
            <button
              type="button"
              className="font-semibold underline"
              onClick={() => go({ customer: undefined })}
            >
              Show every customer
            </button>
          </p>
        )}

        <section aria-labelledby="invoices-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="invoices-heading" className="flex items-center gap-2 text-xl font-bold">
            <ReceiptText aria-hidden className="size-5 text-brand-600" /> Invoices
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={INVOICE_ERROR} />
          ) : items.length === 0 ? (
            <div className="mt-3 space-y-2">
              <p>{filtered ? "No invoices match these filters." : "No invoices yet."}</p>
              {filtered && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() =>
                    go({
                      q: undefined,
                      status: undefined,
                      site: undefined,
                      customer: undefined,
                      from: undefined,
                      to: undefined,
                    })
                  }
                >
                  Clear filters
                </button>
              )}
            </div>
          ) : (
            <>
              <InvoiceTable items={items} />
              <InvoiceCards items={items} />
              {(search.after || list.data?.next_cursor) && (
                <nav aria-label="Pages" className="mt-4 flex flex-wrap gap-2">
                  {search.after && (
                    <button type="button" className="btn btn-outline" onClick={() => go({})}>
                      Newest invoices
                    </button>
                  )}
                  {list.data?.next_cursor && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() =>
                        void navigate({
                          to: "/finance/invoices",
                          search: { ...search, after: list.data.next_cursor ?? undefined },
                        })
                      }
                    >
                      Older invoices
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

function StatusPills({ i }: { i: InvoiceSummary }) {
  const paid = paymentState(i);
  return (
    <span className="inline-flex flex-wrap gap-1">
      <Pill tone={INVOICE_STATUS_TONE[i.status]}>{INVOICE_STATUS_LABEL[i.status]}</Pill>
      {paid && <Pill tone={paid.tone}>{paid.label}</Pill>}
    </span>
  );
}

function InvoiceTable({ items }: { items: InvoiceSummary[] }) {
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line max-sm:hidden">
      <table className="w-full min-w-[56rem] border-collapse text-sm">
        <caption className="sr-only">Sales invoices, newest first</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            {["Invoice", "Customer", "Order", "Site", "Date", "Due"].map((h) => (
              <th key={h} scope="col" className={th}>
                {h}
              </th>
            ))}
            <th scope="col" className={clsx(th, "text-right")}>
              Total (KES)
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Still due
            </th>
            <th scope="col" className={th}>
              Status
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((i) => (
            <tr key={i.id} data-testid="invoice-row">
              <td className={th}>
                <Link
                  to="/finance/invoices/$invoiceId"
                  params={{ invoiceId: i.id }}
                  className="font-mono font-semibold"
                >
                  {invoiceLabel(i)}
                </Link>
              </td>
              <td className={th}>
                {i.customer_name}
                {i.document_style === "plain" && (
                  <span className="block text-xs text-ink-subtle">Plain documents</span>
                )}
              </td>
              <td className={clsx(th, "font-mono")}>{orderRef(i.order_number)}</td>
              <td className={th}>{i.site_name}</td>
              <td className={clsx(th, "whitespace-nowrap")}>{formatDate(i.invoice_date)}</td>
              <td className={clsx(th, "whitespace-nowrap")}>{formatDate(i.due_date)}</td>
              <td className={clsx(th, "text-right tabular-nums")}>{amount(i.gross)}</td>
              <td className={clsx(th, "text-right tabular-nums")}>
                {i.balance_due != null ? amount(i.balance_due) : "—"}
              </td>
              <td className={th}>
                <StatusPills i={i} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** Design F2p: the phone list. */
function InvoiceCards({ items }: { items: InvoiceSummary[] }) {
  return (
    <ul className="mt-4 flex flex-col gap-2 sm:hidden" aria-label="Invoices">
      {items.map((i) => (
        <li key={i.id}>
          <Link
            to="/finance/invoices/$invoiceId"
            params={{ invoiceId: i.id }}
            className="flex flex-col gap-1 rounded-control border border-line bg-white px-4 py-3 text-ink no-underline"
          >
            <span className="flex items-center justify-between gap-2">
              <span className="font-mono font-semibold">{invoiceLabel(i)}</span>
              <span className="font-bold tabular-nums">KES {amount(i.gross)}</span>
            </span>
            <span className="text-sm">{i.customer_name}</span>
            <span className="flex items-center justify-between gap-2 text-xs text-ink-subtle">
              <span>
                {formatDate(i.invoice_date)} · due {formatDate(i.due_date)}
              </span>
              <StatusPills i={i} />
            </span>
          </Link>
        </li>
      ))}
    </ul>
  );
}
