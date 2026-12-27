//! Daily reconciliation (plan `finance-revision` F5): finance's morning page. Every branch's
//! day on one page, what still needs a person, and money moved between Medina's accounts.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { FinanceShell } from "../FinanceShell";
import { amount, financeAccess } from "../finance";
import {
  ACCOUNT_STATE,
  DAY_ERROR,
  DAY_STATUS,
  ITEM_LABEL,
  useExplain,
  useReconciliation,
  type AccountDay,
  type OpenItem,
  type Reconciliation,
} from "./api";
import { Badge, ReasonDialog } from "./parts";
import { MoveMoney, TransferList } from "./Transfers";

export function ReconciliationPage({ day }: { day?: string }) {
  const navigate = useNavigate();
  const manage = financeAccess(useCurrentMe()).manage;
  const page = useReconciliation(day);
  return (
    <FinanceShell tab="reconciliation" crumbs={[{ label: "Daily reconciliation" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-4">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Daily reconciliation
            </h1>
            <p className="mt-1">Every branch&apos;s money for one day, and what needs a person.</p>
          </div>
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Day
            <input
              type="date"
              max={localToday()}
              className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
              value={day ?? page.data?.day ?? ""}
              onChange={(e) =>
                void navigate({
                  to: "/finance/reconciliation",
                  search: { day: e.target.value || undefined },
                })
              }
            />
          </label>
        </header>
        {page.isPending ? (
          <Loading />
        ) : page.error ? (
          <ErrorNotice error={page.error} friendly={DAY_ERROR} />
        ) : (
          <>
            <Branches page={page.data} />
            <Items items={page.data.items} manage={manage} />
          </>
        )}
        <section className="glass flex flex-col gap-4 px-5 py-5" aria-label="Money moved">
          <div>
            <h2 className="text-lg font-bold">Money moved between our accounts</h2>
            <p className="text-sm text-ink-subtle">
              Till money sent to Gulf and cash banked. Never counted as a sale.
            </p>
          </div>
          <TransferList open empty="Everything moved is on both statements." />
          {manage && (
            <details>
              <summary className="cursor-pointer font-semibold">Record money moved</summary>
              <div className="mt-3">
                <MoveMoney />
              </div>
            </details>
          )}
        </section>
      </div>
    </FinanceShell>
  );
}

function Account({ a }: { a: AccountDay }) {
  return (
    <div className="flex flex-col items-start gap-1">
      <Badge of={ACCOUNT_STATE} value={a.state} />
      <span className="text-xs whitespace-nowrap tabular-nums">
        {amount(a.recorded)}
        {a.statement != null && a.state !== "agrees" && ` / ${amount(a.statement)}`}
      </span>
    </div>
  );
}

const HEADS = [
  "Branch",
  "Cash",
  "Till",
  "Gulf",
  "Money in with no customer",
  "Recorded, not on statement",
  "Day",
];

function Branches({ page }: { page: Reconciliation }) {
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-label="Every branch">
      <h2 className="text-lg font-bold">Every branch, {formatDate(page.day)}</h2>
      <div className="overflow-x-auto">
        <table className="w-full min-w-[52rem] text-left text-sm">
          <thead>
            <tr className="border-b border-line">
              {HEADS.map((h) => (
                <th key={h} scope="col" className="py-2 pr-3 font-semibold">
                  {h}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {page.branches.map((b) => (
              <tr key={b.branch_id} className="border-b border-line align-top">
                <th scope="row" className="py-2 pr-3 font-semibold">
                  <Link
                    to="/finance/close-day"
                    search={{ branch: b.branch_id, day: page.day }}
                    className="text-brand-700 hover:underline"
                  >
                    {b.branch_name}
                  </Link>
                </th>
                <td className="py-2 pr-3 whitespace-nowrap tabular-nums">
                  {b.counted == null ? (
                    "—"
                  ) : (
                    <>
                      {amount(b.counted)}
                      {Number(b.difference) !== 0 && (
                        <span className="block text-xs font-bold text-danger">
                          {amount(b.difference?.replace("-", ""))}{" "}
                          {b.difference?.startsWith("-") ? "short" : "over"}
                        </span>
                      )}
                    </>
                  )}
                </td>
                <td className="py-2 pr-3">
                  <Account a={b.till} />
                </td>
                <td className="py-2 pr-3">
                  <Account a={b.gulf} />
                </td>
                <td className="py-2 pr-3 tabular-nums">
                  {b.unmatched_lines === 0
                    ? "0"
                    : `${b.unmatched_lines}, KES ${amount(b.unmatched_amount)}`}
                </td>
                <td className="py-2 pr-3 tabular-nums">{b.not_on_statement}</td>
                <td className="py-2">
                  <Badge of={DAY_STATUS} value={b.day_status} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function Items({ items, manage }: { items: OpenItem[]; manage: boolean }) {
  const [item, setItem] = useState<OpenItem | null>(null);
  const explain = useExplain();
  const idem = useIdempotencyKey();
  const open = items.filter((i) => !i.explanation).length;
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-label="Needs a person">
      <h2 className="text-lg font-bold">Needs a person ({open})</h2>
      {items.length === 0 ? (
        <p className="text-sm text-ink-subtle">Nothing is open. Well done.</p>
      ) : (
        <ul className="flex flex-col gap-2 text-sm">
          {items.map((i) => (
            <li
              key={`${i.kind}-${i.object_id}`}
              data-testid="open-item"
              className={clsx(
                "flex flex-wrap items-center justify-between gap-2 border-t border-line pt-2",
                i.explanation && "text-ink-subtle",
              )}
            >
              <div className="flex min-w-0 flex-col">
                <span className="font-semibold">
                  {ITEM_LABEL[i.kind] ?? i.kind}: KES {amount(i.amount)}
                  {i.other_amount != null && `, Medina has KES ${amount(i.other_amount)}`}
                </span>
                <span>
                  {[i.branch_name, formatDate(i.date), i.reference, i.who]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
                {i.explanation && (
                  <span>
                    Explained by {i.explained_by_name}: {i.explanation}
                  </span>
                )}
              </div>
              {manage &&
                !i.explanation &&
                (i.kind === "no_customer" ? (
                  <Link to="/finance/matching/mpesa" className="btn btn-outline">
                    Match it
                  </Link>
                ) : (
                  <button
                    type="button"
                    className="btn btn-outline"
                    onClick={() => {
                      explain.reset();
                      setItem(i);
                    }}
                  >
                    Explain
                  </button>
                ))}
            </li>
          ))}
        </ul>
      )}
      {item && (
        <ReasonDialog
          title="Explain this"
          description={`${ITEM_LABEL[item.kind] ?? item.kind}, KES ${amount(item.amount)}. An explanation is kept and can't be changed.`}
          label="What happened?"
          action="Save"
          pending={explain.isPending}
          error={explain.error}
          onClose={() => setItem(null)}
          onSave={(reason) =>
            explain.mutate(
              { item, reason, idem: idem.key() },
              { onSuccess: () => setItem(null), onSettled: idem.renew },
            )
          }
        />
      )}
    </section>
  );
}
