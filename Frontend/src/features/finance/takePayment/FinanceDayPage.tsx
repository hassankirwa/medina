//! Today's checks (plan `finance-revision` F4): for a day, the delivery runs' cash with any
//! driver shortage, the orders let go before payment, and orders delivered and paid but not
//! yet invoiced. Finance sees every branch; a head of branch sees their own.

import { Link, useNavigate } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { orderReference } from "../../warehouse/warehouse";
import { FinanceShell } from "../FinanceShell";
import { amount } from "../finance";
import { PAY_ERROR, RELEASE_LABEL, useFinanceDay } from "./api";
import { CashFigures } from "./CashFigures";

function Section({
  title,
  empty,
  children,
}: {
  title: string;
  empty: boolean;
  children: ReactNode;
}) {
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-label={title}>
      <h2 className="text-lg font-bold">{title}</h2>
      {empty ? <p className="text-sm text-ink-subtle">Nothing for this day.</p> : children}
    </section>
  );
}

export function FinanceDayPage({ date }: { date?: string }) {
  const navigate = useNavigate();
  const day = useFinanceDay(date);
  return (
    <FinanceShell tab="day" counter crumbs={[{ label: "Today's checks" }]}>
      <div className="mx-auto flex max-w-5xl flex-col gap-4">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Today&apos;s checks
            </h1>
            <p className="mt-1">
              Drivers&apos; cash, orders let go before payment, and what to invoice.
            </p>
          </div>
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Day
            <input
              type="date"
              className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
              value={date ?? day.data?.day ?? ""}
              onChange={(e) =>
                void navigate({ to: "/finance/day", search: { date: e.target.value || undefined } })
              }
            />
          </label>
        </header>
        {day.isPending ? (
          <Loading />
        ) : day.error ? (
          <ErrorNotice error={day.error} friendly={PAY_ERROR} />
        ) : (
          <>
            <Section title="Delivery runs' cash" empty={day.data.runs.length === 0}>
              <ul className="flex flex-col gap-3">
                {day.data.runs.map((r) => (
                  <li key={r.run_id} data-testid="day-run" className="border-t border-line pt-2">
                    <p className="font-semibold">
                      <Link
                        to="/dispatch/runs/$runId"
                        params={{ runId: r.run_id }}
                        className="text-brand-700 hover:underline"
                      >
                        {r.run_code}
                      </Link>{" "}
                      · {r.branch_name} · {r.driver ?? "no driver named"}
                    </p>
                    <CashFigures cash={r} />
                  </li>
                ))}
              </ul>
            </Section>
            <Section title="Let go before payment" empty={day.data.releases.length === 0}>
              <ul className="flex flex-col gap-2 text-sm">
                {day.data.releases.map((r) => (
                  <li key={r.id}>
                    <Link
                      to="/sales/orders/$orderId"
                      params={{ orderId: r.order_id }}
                      className="font-semibold text-brand-700 hover:underline"
                    >
                      {orderReference(r.order_number)}
                    </Link>{" "}
                    · {r.customer_name} · {r.branch_name} · {RELEASE_LABEL[r.kind] ?? r.kind} by{" "}
                    {r.released_by_name ?? "—"}, {formatDateTime(r.released_at)}: {r.reason}
                  </li>
                ))}
              </ul>
            </Section>
            <Section
              title="Delivered and paid, not invoiced"
              empty={day.data.to_invoice.length === 0}
            >
              <ul className="flex flex-col gap-2 text-sm">
                {day.data.to_invoice.map((o) => (
                  <li key={o.order_id}>
                    <Link
                      to="/sales/orders/$orderId"
                      params={{ orderId: o.order_id }}
                      className="font-semibold text-brand-700 hover:underline"
                    >
                      {orderReference(o.order_number)}
                    </Link>{" "}
                    · {o.customer_name} · {o.branch_name} · delivered {o.delivered_on} · KES{" "}
                    {amount(o.uninvoiced)} to invoice
                  </li>
                ))}
              </ul>
            </Section>
          </>
        )}
      </div>
    </FinanceShell>
  );
}
