//! Refunds (plan `finance-revision` section 8, F6): the ones waiting for a step first, every
//! one on request.

import { Link, useNavigate } from "@tanstack/react-router";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField } from "../../../components/Form";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { FinanceShell } from "../FinanceShell";
import { amount } from "../finance";
import { Badge } from "../dailyClose/parts";
import {
  isRefundStatus,
  REFUND_ERROR,
  REFUND_METHOD,
  REFUND_STATUS,
  REFUND_STATUSES,
  refundAccess,
  useRefunds,
  type Refund,
  type RefundStatus,
} from "./api";

export interface RefundsSearch {
  show?: RefundStatus | "all";
  after?: string;
}

export function RefundsPage({ show, after }: RefundsSearch) {
  const navigate = useNavigate();
  const access = refundAccess(useCurrentMe());
  const list = useRefunds({
    open: show === undefined,
    status: isRefundStatus(show) ? show : undefined,
    after,
  });
  const go = (search: RefundsSearch) => void navigate({ to: "/finance/refunds", search });
  return (
    <FinanceShell tab="refunds" refunds crumbs={[{ label: "Refunds" }]}>
      <div className="mx-auto flex max-w-5xl flex-col gap-4">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Refunds</h1>
            <p className="mt-1">Money going back to customers, from asking to the statement.</p>
          </div>
          {access.request && (
            <Link to="/finance/refunds/new" className="btn btn-primary">
              Ask for a refund
            </Link>
          )}
        </header>
        <section className="glass flex flex-col gap-3 px-5 py-5" aria-label="Refunds">
          <SelectField
            label="Show"
            className="max-w-xs"
            value={show ?? ""}
            onChange={(v) => go({ show: v === "all" ? "all" : isRefundStatus(v) ? v : undefined })}
            options={[
              { value: "", label: "Not finished" },
              { value: "all", label: "All" },
              ...REFUND_STATUSES.map((s) => ({ value: s, label: REFUND_STATUS[s].label })),
            ]}
          />
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} friendly={REFUND_ERROR} />
          ) : list.data.items.length === 0 ? (
            <p className="text-sm text-ink-subtle">
              {show === undefined ? "No refund is waiting for anyone." : "No refunds here."}
            </p>
          ) : (
            <RefundList items={list.data.items} />
          )}
          {(after || list.data?.next_cursor) && (
            <nav aria-label="Pages" className="flex flex-wrap gap-2">
              {after && (
                <button type="button" className="btn btn-outline" onClick={() => go({ show })}>
                  Newest
                </button>
              )}
              {list.data?.next_cursor && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() => go({ show, after: list.data.next_cursor ?? undefined })}
                >
                  Older
                </button>
              )}
            </nav>
          )}
        </section>
      </div>
    </FinanceShell>
  );
}

function RefundList({ items }: { items: Refund[] }) {
  return (
    <ul className="flex flex-col divide-y divide-line text-sm">
      {items.map((r) => (
        <li
          key={r.id}
          data-testid="refund"
          className="flex flex-wrap items-center justify-between gap-2 py-3"
        >
          <div className="flex min-w-0 flex-col">
            <span className="flex flex-wrap items-center gap-2">
              <Link
                to="/finance/refunds/$refundId"
                params={{ refundId: r.id }}
                className="font-semibold text-brand-700 hover:underline"
              >
                {r.code}
              </Link>
              <Badge of={REFUND_STATUS} value={r.status} />
            </span>
            <span>
              {r.customer_name} · {r.branch_name} · {REFUND_METHOD[r.method]}
            </span>
            <span className="text-ink-subtle">
              Asked for by {r.requested_by_name}, {formatDateTime(r.requested_at)}
            </span>
          </div>
          <span className="font-bold tabular-nums">KES {amount(r.amount)}</span>
        </li>
      ))}
    </ul>
  );
}
