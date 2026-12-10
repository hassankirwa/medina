//! Finance → Invoices → Ready to invoice (designs F1, F3b; plan `finance` phase 7.7): the
//! deliveries not yet on an invoice, filtered by site, customer and delivery dates (in the URL);
//! one button drafts an invoice for every waiting delivery (invoicing timing decides how they
//! group); then finance ticks drafts and issues them together. Each draft issues on its own:
//! the results list says which were issued and why any was refused (Q1).

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { CheckCircle2, FilePlus2, Send, Truck, XCircle } from "lucide-react";
import { useMemo, useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { InvoicesNav } from "./InvoicesNav";
import {
  INVOICE_ERROR,
  invoiceAccess,
  orderRef,
  type BulkIssueResult,
  type InvoiceSummary,
} from "./invoices";
import { useBulkIssue, useGenerateInvoices, useInvoices, useReadyToInvoice } from "./invoicesApi";

export interface ReadySearch {
  site?: string;
  customer?: string;
  from?: string;
  to?: string;
}

const select =
  "min-h-11 min-w-0 flex-1 basis-40 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function ReadyToInvoicePage(search: ReadySearch) {
  const me = useCurrentMe();
  const access = invoiceAccess(me);
  const navigate = useNavigate();
  const go = (next: ReadySearch) =>
    void navigate({ to: "/finance/invoices/ready", search: { ...search, ...next }, replace: true });
  const ready = useReadyToInvoice(
    {
      site_id: search.site,
      customer_id: search.customer,
      from: search.from,
      to: search.to,
    },
    access.read,
  );
  // The customer choices: everyone with a waiting delivery at the chosen site.
  const choices = useReadyToInvoice({ site_id: search.site }, access.read);
  const customers = useMemo(() => {
    const seen = new Map<string, string>();
    for (const d of choices.data ?? []) seen.set(d.customer_id, d.customer_name);
    return [...seen].sort((a, b) => a[1].localeCompare(b[1]));
  }, [choices.data]);
  const filtered = !!(search.site || search.customer || search.from || search.to);

  return (
    <FinanceShell
      tab="invoices"
      crumbs={[{ label: "Invoices", to: "/finance/invoices" }, { label: "Ready to invoice" }]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <InvoicesNav current="ready" />
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Ready to invoice</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            Deliveries not yet on an invoice. Draft invoices for them, check the drafts, then issue
            them together. Issuing posts each invoice to the customer&apos;s account.
          </p>
        </header>

        <form
          role="search"
          aria-label="Delivery filters"
          className="flex flex-wrap items-center gap-2.5"
          onSubmit={(e) => e.preventDefault()}
        >
          <select
            aria-label="Site"
            className={select}
            value={search.site ?? ""}
            onChange={(e) => go({ site: e.target.value || undefined, customer: undefined })}
          >
            <option value="">All sites</option>
            {me.branches.map((b) => (
              <option key={b.branch.id} value={b.branch.id}>
                {b.branch.name}
              </option>
            ))}
          </select>
          <select
            aria-label="Customer"
            className={select}
            value={search.customer ?? ""}
            onChange={(e) => go({ customer: e.target.value || undefined })}
          >
            <option value="">All customers</option>
            {customers.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
          <label className="flex items-center gap-2 text-sm font-medium">
            Delivered from
            <input
              type="date"
              className={clsx(inputClass, "w-auto")}
              value={search.from ?? ""}
              onChange={(e) => go({ from: e.target.value || undefined })}
            />
          </label>
          <label className="flex items-center gap-2 text-sm font-medium">
            to
            <input
              type="date"
              className={clsx(inputClass, "w-auto")}
              value={search.to ?? ""}
              onChange={(e) => go({ to: e.target.value || undefined })}
            />
          </label>
          {filtered && (
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() =>
                go({ site: undefined, customer: undefined, from: undefined, to: undefined })
              }
            >
              Clear filters
            </button>
          )}
        </form>

        <section aria-labelledby="ready-heading" className="glass px-5 py-5 sm:px-7">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <h2 id="ready-heading" className="flex items-center gap-2 text-xl font-bold">
              <Truck aria-hidden className="size-5 text-brand-600" /> Delivered, not invoiced
            </h2>
            {access.manage && <Generate disabled={!ready.data?.length && !filtered} />}
          </div>
          {ready.isPending ? (
            <Loading />
          ) : ready.error ? (
            <ErrorNotice error={ready.error} className="mt-3" friendly={INVOICE_ERROR} />
          ) : ready.data.length === 0 ? (
            <p className="mt-3">
              {filtered
                ? "No delivery waiting matches these filters."
                : "Every delivery is on an invoice."}
            </p>
          ) : (
            <ReadyTable items={ready.data} />
          )}
        </section>

        <Drafts manage={access.manage} />
      </div>
    </FinanceShell>
  );
}

function Generate({ disabled }: { disabled: boolean }) {
  const generate = useGenerateInvoices();
  const idem = useIdempotencyKey();
  const [made, setMade] = useState<number | null>(null);
  return (
    <div className="flex flex-col items-end gap-1">
      <button
        type="button"
        className="btn btn-primary"
        disabled={disabled || generate.isPending}
        onClick={() =>
          generate.mutate(
            { key: idem.key() },
            {
              onSuccess: (ids) => {
                idem.renew();
                setMade(ids.length);
              },
            },
          )
        }
      >
        {generate.isPending ? <Spinner /> : <FilePlus2 aria-hidden className="size-5" />} Draft
        invoices
      </button>
      <p className="text-xs text-ink-subtle">For every delivery waiting, not only those shown.</p>
      {made != null && (
        <p role="status" className="text-sm font-semibold text-success">
          {made === 0
            ? "No new drafts: every delivery is already on one."
            : `${made} draft invoice${made === 1 ? "" : "s"} made.`}
        </p>
      )}
      {generate.error && <ErrorNotice error={generate.error} friendly={INVOICE_ERROR} />}
    </div>
  );
}

function ReadyTable({
  items,
}: {
  items: NonNullable<ReturnType<typeof useReadyToInvoice>["data"]>;
}) {
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[48rem] border-collapse text-sm">
        <caption className="sr-only">Deliveries not yet invoiced, oldest first</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            {["Delivered", "Order", "Customer", "Site", "Item"].map((h) => (
              <th key={h} scope="col" className="px-3 py-2">
                {h}
              </th>
            ))}
            <th scope="col" className="px-3 py-2 text-right">
              Qty
            </th>
            <th scope="col" className="px-3 py-2 text-right">
              Price (KES)
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((d) => (
            <tr key={d.delivery_id} data-testid="ready-row">
              <td className="px-3 py-2 whitespace-nowrap">{formatDate(d.delivered_on)}</td>
              <td className="px-3 py-2">
                <Link
                  to="/sales/orders/$orderId"
                  params={{ orderId: d.order_id }}
                  className="font-mono"
                >
                  {orderRef(d.order_number)}
                </Link>
                {!d.order_complete && (
                  <span className="block text-xs text-ink-subtle">Order still open</span>
                )}
              </td>
              <td className="px-3 py-2">{d.customer_name}</td>
              <td className="px-3 py-2">{d.site_name}</td>
              <td className="px-3 py-2">{d.product_name}</td>
              <td className="px-3 py-2 text-right tabular-nums">
                {d.quantity} {d.unit_code}
              </td>
              <td className="px-3 py-2 text-right tabular-nums">{amount(d.unit_price)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Drafts({ manage }: { manage: boolean }) {
  const drafts = useInvoices({ status: "draft", limit: 200 });
  const issue = useBulkIssue();
  const idem = useIdempotencyKey();
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [results, setResults] = useState<BulkIssueResult[] | null>(null);
  const items = drafts.data?.items ?? [];
  const chosen = items.filter((i) => picked.has(i.id));
  const all = items.length > 0 && chosen.length === items.length;
  const toggle = (id: string) =>
    setPicked((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  // The drafts as they were when issued, to name each result once the list has moved on.
  const [shown, setShown] = useState<Map<string, InvoiceSummary>>(new Map());

  return (
    <section aria-labelledby="drafts-heading" className="glass px-5 py-5 sm:px-7">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 id="drafts-heading" className="flex items-center gap-2 text-xl font-bold">
          <Send aria-hidden className="size-5 text-brand-600" /> Drafts to issue
        </h2>
        {manage && items.length > 0 && (
          <button
            type="button"
            className="btn btn-primary"
            disabled={chosen.length === 0 || issue.isPending}
            onClick={() => {
              setShown(new Map(items.map((i) => [i.id, i])));
              issue.mutate(
                {
                  invoices: chosen.map((i) => ({ id: i.id, expected_version: i.version })),
                  key: idem.key(),
                },
                {
                  onSuccess: (r) => {
                    idem.renew();
                    setResults(r);
                    setPicked(new Set());
                  },
                },
              );
            }}
          >
            {issue.isPending && <Spinner />} Issue {chosen.length || ""} selected
          </button>
        )}
      </div>
      {issue.error && <ErrorNotice error={issue.error} className="mt-3" friendly={INVOICE_ERROR} />}
      {results && <Results results={results} names={shown} onClose={() => setResults(null)} />}
      {drafts.isPending ? (
        <Loading />
      ) : drafts.error ? (
        <ErrorNotice error={drafts.error} className="mt-3" friendly={INVOICE_ERROR} />
      ) : items.length === 0 ? (
        <p className="mt-3">No draft invoices. Draft them from the deliveries above.</p>
      ) : (
        <div className="mt-4 overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[44rem] border-collapse text-sm">
            <caption className="sr-only">Draft invoices</caption>
            <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
              <tr className="text-left">
                {manage && (
                  <th scope="col" className="w-10 px-3 py-2">
                    <input
                      type="checkbox"
                      className="size-5"
                      aria-label="Select every draft"
                      checked={all}
                      onChange={() => setPicked(all ? new Set() : new Set(items.map((i) => i.id)))}
                    />
                  </th>
                )}
                {["Draft", "Customer", "Order", "Site", "Lines"].map((h) => (
                  <th key={h} scope="col" className="px-3 py-2">
                    {h}
                  </th>
                ))}
                <th scope="col" className="px-3 py-2 text-right">
                  Total (KES)
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {items.map((i) => (
                <tr key={i.id} data-testid="draft-row">
                  {manage && (
                    <td className="px-3 py-2">
                      <input
                        type="checkbox"
                        className="size-5"
                        aria-label={`Select the draft for ${i.customer_name}, ${orderRef(i.order_number)}`}
                        checked={picked.has(i.id)}
                        onChange={() => toggle(i.id)}
                      />
                    </td>
                  )}
                  <td className="px-3 py-2">
                    <Link to="/finance/invoices/$invoiceId" params={{ invoiceId: i.id }}>
                      Open draft
                    </Link>
                  </td>
                  <td className="px-3 py-2">
                    {i.customer_name}
                    {i.document_style === "plain" && (
                      <span className="ml-2">
                        <Pill tone="bg-line text-ink">Plain</Pill>
                      </span>
                    )}
                  </td>
                  <td className="px-3 py-2 font-mono">{orderRef(i.order_number)}</td>
                  <td className="px-3 py-2">{i.site_name}</td>
                  <td className="px-3 py-2">{i.line_count}</td>
                  <td className="px-3 py-2 text-right tabular-nums">{amount(i.gross)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

/** Design F3b: what each draft came to. */
function Results({
  results,
  names,
  onClose,
}: {
  results: BulkIssueResult[];
  names: Map<string, InvoiceSummary>;
  onClose: () => void;
}) {
  const issued = results.filter((r) => r.issued).length;
  return (
    <div
      role="status"
      aria-labelledby="results-heading"
      className="mt-4 flex flex-col gap-3 rounded-card border border-line bg-white px-4 py-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 id="results-heading" className="font-bold">
          {issued} of {results.length} issued
        </h3>
        <button type="button" className="btn btn-ghost" onClick={onClose}>
          Dismiss
        </button>
      </div>
      <ul className="flex flex-col divide-y divide-line text-sm">
        {results.map((r) => {
          const i = names.get(r.id);
          return (
            <li key={r.id} data-testid="issue-result" className="flex items-start gap-2 py-2">
              {r.issued ? (
                <CheckCircle2 aria-hidden className="mt-0.5 size-4 shrink-0 text-success" />
              ) : (
                <XCircle aria-hidden className="mt-0.5 size-4 shrink-0 text-danger" />
              )}
              <div>
                <Link
                  to="/finance/invoices/$invoiceId"
                  params={{ invoiceId: r.id }}
                  className="font-semibold"
                >
                  {r.code ?? "Draft"}
                </Link>{" "}
                {i && `· ${i.customer_name} · ${orderRef(i.order_number)}`}
                {r.error && (
                  <p className="text-danger">{INVOICE_ERROR[r.error.code] ?? r.error.message}</p>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
