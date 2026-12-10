//! Finance → Credit notes → New (design F4 new; plan `finance` phase 7.8, Q2): pick the issued
//! invoice, then the reason and what to credit. Finance raises any reason anywhere; a sales
//! supervisor raises damage or a short delivery on their sites' invoices. It saves as a draft;
//! the maker submits it and the director approves it.

import { Link, useNavigate } from "@tanstack/react-router";
import { Search } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { inputClass } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { InvoicesNav } from "../invoices/InvoicesNav";
import {
  INVOICE_ERROR,
  creditAccess,
  invoiceLabel,
  reasonsFor,
  type Invoice,
} from "../invoices/invoices";
import { useCreateCreditNote, useInvoice, useInvoices } from "../invoices/invoicesApi";
import { CreditForm } from "./CreditForm";

export function NewCreditNotePage({ invoice }: { invoice?: string }) {
  const access = creditAccess(useCurrentMe());
  return (
    <FinanceShell
      tab="invoices"
      credit
      crumbs={[{ label: "Credit notes", to: "/finance/credit-notes" }, { label: "New" }]}
    >
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <InvoicesNav current="credit" />
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">New credit note</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            A credit note reduces what the customer owes on an issued invoice. The director approves
            it before it posts; it then settles the invoice and any rest stays on the
            customer&apos;s account.
          </p>
        </header>
        {!access.raise ? (
          <p>Your roles don&apos;t allow raising credit notes.</p>
        ) : invoice ? (
          <ForInvoice id={invoice} />
        ) : (
          <PickInvoice />
        )}
      </div>
    </FinanceShell>
  );
}

function PickInvoice() {
  const me = useCurrentMe();
  const access = creditAccess(me);
  const navigate = useNavigate();
  const [q, setQ] = useState("");
  const sites = me.branches.filter(
    (b) => access.finance || access.raiseBranches.includes(b.branch.id),
  );
  const [site, setSite] = useState<string | undefined>(
    access.finance ? undefined : (me.working_branch_id ?? access.raiseBranches[0]),
  );
  const list = useInvoices(
    { status: "issued", q: q.trim() || undefined, site_id: site, limit: 20 },
    access.finance || !!site,
  );
  return (
    <section aria-labelledby="pick-heading" className="glass flex flex-col gap-3 px-5 py-5 sm:px-7">
      <h2 id="pick-heading" className="text-xl font-bold">
        Which invoice?
      </h2>
      <div className="flex flex-wrap gap-2.5">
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
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        </label>
        {(access.finance || sites.length > 1) && (
          <select
            aria-label="Site"
            className={`${inputClass} w-auto`}
            value={site ?? ""}
            onChange={(e) => setSite(e.target.value || undefined)}
          >
            {access.finance && <option value="">All sites</option>}
            {sites.map((b) => (
              <option key={b.branch.id} value={b.branch.id}>
                {b.branch.name}
              </option>
            ))}
          </select>
        )}
      </div>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} friendly={INVOICE_ERROR} />
      ) : list.data.items.length === 0 ? (
        <p>No issued invoice matches.</p>
      ) : (
        <ul className="flex flex-col divide-y divide-line">
          {list.data.items.map((i) => (
            <li key={i.id}>
              <button
                type="button"
                className="flex w-full flex-wrap items-center justify-between gap-2 py-3 text-left hover:bg-brand-50/50"
                onClick={() =>
                  void navigate({ to: "/finance/credit-notes/new", search: { invoice: i.id } })
                }
              >
                <span className="font-mono font-semibold">{invoiceLabel(i)}</span>
                <span>{i.customer_name}</span>
                <span className="text-sm text-ink-subtle">{formatDate(i.invoice_date)}</span>
                <span className="tabular-nums">KES {amount(i.gross)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function ForInvoice({ id }: { id: string }) {
  const invoice = useInvoice(id);
  if (invoice.isPending) return <Loading />;
  if (invoice.error) return <ErrorNotice error={invoice.error} friendly={INVOICE_ERROR} />;
  return <Raise invoice={invoice.data} />;
}

function Raise({ invoice: i }: { invoice: Invoice }) {
  const access = creditAccess(useCurrentMe());
  const create = useCreateCreditNote();
  const idem = useIdempotencyKey();
  const navigate = useNavigate();
  if (i.status !== "issued")
    return <p>Only an issued invoice is credited. {invoiceLabel(i)} is not issued.</p>;
  return (
    <section className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <p>
        Crediting{" "}
        <Link
          to="/finance/invoices/$invoiceId"
          params={{ invoiceId: i.id }}
          className="font-mono font-semibold"
        >
          {invoiceLabel(i)}
        </Link>{" "}
        · {i.customer_name} · KES {amount(i.gross)}
        {i.balance_due != null && ` · KES ${amount(i.balance_due)} still due`}
      </p>
      <CreditForm
        invoice={i}
        reasons={reasonsFor(access)}
        submitLabel="Save draft"
        pending={create.isPending}
        error={create.error}
        onCancel={() =>
          void navigate({ to: "/finance/credit-notes/new", search: { invoice: undefined } })
        }
        onSubmit={(d) =>
          create.mutate(
            { invoice_id: i.id, ...d, key: idem.key() },
            {
              onSuccess: (n) => {
                idem.renew();
                void navigate({
                  to: "/finance/credit-notes/$creditNoteId",
                  params: { creditNoteId: n.id },
                });
              },
            },
          )
        }
      />
    </section>
  );
}
