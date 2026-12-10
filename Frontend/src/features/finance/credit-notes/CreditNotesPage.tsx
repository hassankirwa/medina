//! Finance → Credit notes (design F4 list; plan `finance` phase 7.8): newest first with the
//! invoice, customer, reason, amount and status. Finance and the director see them all; a sales
//! supervisor sees their sites'. The status filter lives in the URL.

import { Link, useNavigate } from "@tanstack/react-router";
import { FilePlus2 } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { InvoicesNav } from "../invoices/InvoicesNav";
import {
  CREDIT_STATUSES,
  CREDIT_STATUS_LABEL,
  CREDIT_STATUS_TONE,
  INVOICE_ERROR,
  REASON_LABEL,
  creditAccess,
  type CreditNoteStatus,
} from "../invoices/invoices";
import { useCreditNotes } from "../invoices/invoicesApi";

export interface CreditNotesSearch {
  status?: CreditNoteStatus;
  after?: string;
}

export function CreditNotesPage(search: CreditNotesSearch) {
  const access = creditAccess(useCurrentMe());
  const navigate = useNavigate();
  const list = useCreditNotes({ status: search.status, after: search.after }, access.read);
  const items = list.data?.items ?? [];
  const go = (next: CreditNotesSearch) =>
    void navigate({
      to: "/finance/credit-notes",
      search: { status: next.status, after: next.after },
      replace: true,
    });

  return (
    <FinanceShell tab="invoices" credit crumbs={[{ label: "Credit notes" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <InvoicesNav current="credit" />
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Credit notes</h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Credit for damaged goods, a short delivery or a price correction. The director
              approves each one, never the person who raised it; approval posts it.
            </p>
          </div>
          {access.raise && (
            <Link
              to="/finance/credit-notes/new"
              search={{ invoice: undefined }}
              className="btn btn-primary"
            >
              <FilePlus2 aria-hidden className="size-5" /> New credit note
            </Link>
          )}
        </header>
        <nav aria-label="Credit note status" className="flex flex-wrap gap-2">
          {[undefined, ...CREDIT_STATUSES].map((s) => (
            <button
              key={s ?? "all"}
              type="button"
              aria-pressed={search.status === s}
              className={
                search.status === s
                  ? "chip bg-brand-600 px-3 py-1.5 text-sm font-semibold text-white"
                  : "chip bg-line/60 px-3 py-1.5 text-sm font-semibold text-ink"
              }
              onClick={() => go({ status: s })}
            >
              {s ? CREDIT_STATUS_LABEL[s] : "All"}
            </button>
          ))}
        </nav>
        <section className="glass px-5 py-5 sm:px-7">
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} friendly={INVOICE_ERROR} />
          ) : items.length === 0 ? (
            <p>{search.status ? "No credit notes with this status." : "No credit notes yet."}</p>
          ) : (
            <div className="overflow-x-auto rounded-control border border-line">
              <table className="w-full min-w-[52rem] border-collapse text-sm">
                <caption className="sr-only">Credit notes, newest first</caption>
                <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                  <tr className="text-left">
                    {["Credit note", "Invoice", "Customer", "Reason", "Raised"].map((h) => (
                      <th key={h} scope="col" className="px-3 py-2">
                        {h}
                      </th>
                    ))}
                    <th scope="col" className="px-3 py-2 text-right">
                      Amount (KES)
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Status
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {items.map((n) => (
                    <tr key={n.id} data-testid="credit-row">
                      <td className="px-3 py-2">
                        <Link
                          to="/finance/credit-notes/$creditNoteId"
                          params={{ creditNoteId: n.id }}
                          className="font-mono font-semibold"
                        >
                          {n.code ?? "Draft"}
                        </Link>
                      </td>
                      <td className="px-3 py-2 font-mono">{n.invoice_code ?? "—"}</td>
                      <td className="px-3 py-2">{n.customer_name}</td>
                      <td className="px-3 py-2">{REASON_LABEL[n.reason]}</td>
                      <td className="px-3 py-2">
                        {n.created_by_name}
                        <span className="block text-xs text-ink-subtle">
                          {formatDateTime(n.created_at)}
                        </span>
                      </td>
                      <td className="px-3 py-2 text-right tabular-nums">{amount(n.gross)}</td>
                      <td className="px-3 py-2">
                        <Pill tone={CREDIT_STATUS_TONE[n.status]}>
                          {CREDIT_STATUS_LABEL[n.status]}
                        </Pill>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {list.data?.next_cursor && (
            <button
              type="button"
              className="btn btn-outline mt-4"
              onClick={() => go({ ...search, after: list.data.next_cursor ?? undefined })}
            >
              Older credit notes
            </button>
          )}
        </section>
      </div>
    </FinanceShell>
  );
}
