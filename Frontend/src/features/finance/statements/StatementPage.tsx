//! Finance → Statements (designs F9, F9p; plan `finance` phase 5.4): a customer's statement for
//! a period from posted entries only: the balance brought forward, each invoice and payment
//! with the running balance, the closing balance, then the age of what is open. Download as
//! PDF (the printable page), email or WhatsApp it to the customer's accounts contact.

import { Link, useNavigate } from "@tanstack/react-router";
import { Download, Mail, MessageCircle } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { financeAccess } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { CustomerPicker } from "../receipts/CustomerPicker";
import { ActivityTable, AgeingStrip, Balances } from "./parts";
import { STATEMENT_ERROR, mailTo, period, statementText, whatsAppTo } from "./statement";
import { useStatement } from "./statementsApi";

export interface StatementSearch {
  customer?: string;
  from?: string;
  to?: string;
}

export function StatementPage(search: StatementSearch) {
  const access = financeAccess(useCurrentMe());
  const navigate = useNavigate();
  const today = localToday();
  const { from, to } = period(search, today);
  const statement = useStatement(search.customer, from, to, access.read);
  const s = statement.data;
  const go = (next: StatementSearch) =>
    void navigate({ to: "/finance/statements", search: { ...search, ...next }, replace: true });
  const picked =
    s && s.customer.id === search.customer
      ? { id: s.customer.id, code: s.customer.code, name: s.customer.name, home_branch_id: null }
      : null;
  const whatsApp = s ? whatsAppTo(s.customer.phone, statementText(s)) : null;
  const email = s ? mailTo(s.customer.email, s) : null;

  return (
    <FinanceShell tab="statements" crumbs={[{ label: "Statement" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              {s ? `Statement · ${s.customer.name}` : "Customer statement"}
            </h1>
            <p className="mt-1 text-ink-subtle">
              {formatDate(from)} – {formatDate(to)} · built from posted entries only; drafts are not
              shown.
            </p>
          </div>
          {s && (
            <div className="flex flex-wrap gap-2">
              <Link
                to="/finance/statements/$customerId/print"
                params={{ customerId: s.customer.id }}
                search={{ from, to }}
                className="btn btn-outline"
              >
                <Download aria-hidden className="size-4" /> PDF
              </Link>
              {email && (
                <a href={email} className="btn btn-outline">
                  <Mail aria-hidden className="size-4" /> Email
                </a>
              )}
              {whatsApp && (
                <a href={whatsApp} target="_blank" rel="noreferrer" className="btn btn-primary">
                  <MessageCircle aria-hidden className="size-4" /> WhatsApp
                </a>
              )}
            </div>
          )}
        </header>

        <section aria-label="Customer and period" className="glass flex flex-col gap-3 px-5 py-5">
          <CustomerPicker value={picked} onChange={(c) => go({ customer: c?.id })} />
          <div className="grid grid-cols-2 gap-3 sm:max-w-md">
            <Field label="From">
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={from}
                  max={to}
                  onChange={(e) => go({ from: e.target.value || undefined })}
                />
              )}
            </Field>
            <Field label="To">
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={to}
                  max={today}
                  onChange={(e) => go({ to: e.target.value || undefined })}
                />
              )}
            </Field>
          </div>
        </section>

        {!search.customer ? (
          <p className="text-ink-subtle">Choose a customer to see their statement.</p>
        ) : statement.isPending ? (
          <Loading />
        ) : statement.error ? (
          <ErrorNotice error={statement.error} friendly={STATEMENT_ERROR} />
        ) : s ? (
          <section
            aria-labelledby="activity-heading"
            className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
          >
            <h2 id="activity-heading" className="text-xl font-bold">
              Account activity
            </h2>
            <Balances statement={s} />
            <ActivityTable statement={s} />
            <AgeingStrip statement={s} />
            {(s.customer.contact_name || s.customer.phone || s.customer.email) && (
              <p className="text-sm text-ink-subtle">
                Sent to {s.customer.contact_name ?? "the customer"}
                {s.customer.phone ? ` · WhatsApp ${s.customer.phone}` : ""}
                {s.customer.email ? ` · ${s.customer.email}` : ""}
              </p>
            )}
          </section>
        ) : null}
      </div>
    </FinanceShell>
  );
}
