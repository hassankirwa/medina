//! A customer's Account tab (design F9a; plan `finance` phase 5.4): balance, overdue, on
//! account and available credit; the ledger with a running balance from posted entries only;
//! open invoices and unmatched payments. For finance, the director and the auditor
//! (`finance.read`); finance records a payment from here.

import { Link } from "@tanstack/react-router";
import { ArrowRight, Plus } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { localToday } from "../products/stockLabels";
import { amount, financeAccess } from "../finance/finance";
import { sign } from "../finance/payables/runs";
import { ActivityTable, OpenInvoices, Unmatched } from "../finance/statements/parts";
import { STATEMENT_ERROR, defaultPeriod, overdueOf } from "../finance/statements/statement";
import { useStatement } from "../finance/statements/statementsApi";
import type { Customer } from "./api";

export function AccountTab({ customer: c }: { customer: Customer }) {
  const access = financeAccess(useCurrentMe());
  const today = localToday();
  const { from, to } = defaultPeriod(today);
  const statement = useStatement(c.id, from, to, access.read);
  const s = statement.data;
  if (!access.read) {
    return <p className="text-ink-subtle">The customer&apos;s account is for finance.</p>;
  }
  return (
    <div className="flex flex-col gap-5">
      {statement.isPending ? (
        <Loading />
      ) : statement.error ? (
        <ErrorNotice error={statement.error} friendly={STATEMENT_ERROR} />
      ) : s ? (
        <>
          <section
            aria-label="Account figures"
            className="glass flex flex-wrap items-center justify-between gap-4 px-5 py-4 sm:px-7"
          >
            <dl className="grid grow grid-cols-2 gap-4 sm:grid-cols-4">
              <Fig label="Balance" value={`KES ${amount(s.closing_balance)}`} strong />
              <Fig
                label="Overdue"
                value={amount(overdueOf(s.ageing))}
                tone={sign(overdueOf(s.ageing)) > 0 ? "text-danger" : undefined}
              />
              <Fig label="On account" value={amount(s.ageing.unallocated)} />
              <Fig
                label="Available credit"
                value={
                  c.credit.available == null ? "Cash only" : `KES ${amount(c.credit.available)}`
                }
                tone={c.credit.over_limit ? "text-danger" : undefined}
              />
            </dl>
            {access.manage && (
              <Link
                to="/finance/payments/new"
                search={{ customer: c.id }}
                className="btn btn-primary"
              >
                <Plus aria-hidden className="size-4" /> Record payment
              </Link>
            )}
          </section>

          <section
            aria-labelledby="ledger-heading"
            className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h2 id="ledger-heading" className="text-xl font-bold">
                Ledger
              </h2>
              <Link
                to="/finance/statements"
                search={{ customer: c.id }}
                className="inline-flex items-center gap-1 font-semibold"
              >
                Statement <ArrowRight aria-hidden className="size-4" />
              </Link>
              <Link
                to="/finance/invoices"
                search={{ customer: c.id }}
                className="inline-flex items-center gap-1 font-semibold"
              >
                Invoices <ArrowRight aria-hidden className="size-4" />
              </Link>
            </div>
            <p className="text-sm text-ink-subtle">Running balance · posted entries only.</p>
            <ActivityTable statement={s} />
          </section>

          <section className="glass grid gap-6 px-5 py-5 sm:px-7 md:grid-cols-2">
            <OpenInvoices items={s.open_invoices} today={today} />
            <Unmatched items={s.unmatched} />
          </section>
        </>
      ) : null}
    </div>
  );
}

function Fig({
  label,
  value,
  tone,
  strong,
}: {
  label: string;
  value: string;
  tone?: string;
  strong?: boolean;
}) {
  return (
    <div>
      <dt className="text-xs font-semibold text-ink-subtle">{label}</dt>
      <dd
        className={`tabular-nums ${strong ? "text-xl font-extrabold" : "text-lg font-bold"} ${tone ?? ""}`}
      >
        {value}
      </dd>
    </div>
  );
}
