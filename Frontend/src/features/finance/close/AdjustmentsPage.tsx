//! Finance → Month end → Adjustments (plan `finance` phase 9; design J3): manual adjustments,
//! newest first, by status. Finance makes them; the director approves; finance posts.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Plus } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import {
  ADJUSTMENT_STATUSES,
  ADJUSTMENT_STATUS_LABEL,
  ADJUSTMENT_STATUS_TONE,
  CLOSE_ERROR,
  closeAccess,
  type AdjustmentStatus,
} from "./close";
import { useAdjustments } from "./closeApi";
import { CloseNav } from "./CloseNav";

export interface AdjustmentsSearch {
  status?: AdjustmentStatus;
}

export function AdjustmentsPage({ status }: AdjustmentsSearch) {
  const access = closeAccess(useCurrentMe());
  const navigate = useNavigate();
  const list = useAdjustments(status);
  return (
    <FinanceShell
      tab="close"
      crumbs={[{ label: "Month end", to: "/finance/close" }, { label: "Adjustments" }]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <CloseNav current="adjustments" />
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Manual adjustments
            </h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Corrections posted to the Adjustments journal: made by finance, approved by the
              director, posted by finance.
            </p>
          </div>
          {access.manage && (
            <Link
              to="/finance/adjustments/new"
              search={{ line: undefined }}
              className="btn btn-primary"
            >
              <Plus aria-hidden className="size-4" /> New adjustment
            </Link>
          )}
        </header>
        <section
          aria-labelledby="adjustments-heading"
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
        >
          <h2 id="adjustments-heading" className="sr-only">
            Adjustments
          </h2>
          <div role="group" aria-label="Show adjustments" className="flex flex-wrap gap-2">
            {[undefined, ...ADJUSTMENT_STATUSES].map((s) => (
              <button
                key={s ?? "all"}
                type="button"
                aria-pressed={status === s}
                onClick={() => void navigate({ to: "/finance/adjustments", search: { status: s } })}
                className={clsx(
                  "chip border px-2.5 py-1",
                  status === s
                    ? "border-brand-600 bg-brand-50 text-brand-700"
                    : "border-line bg-white text-ink",
                )}
              >
                {s ? ADJUSTMENT_STATUS_LABEL[s] : "All"}
              </button>
            ))}
          </div>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} friendly={CLOSE_ERROR} />
          ) : list.data.items.length === 0 ? (
            <p className="text-sm text-ink-subtle">No adjustments here.</p>
          ) : (
            <ul className="divide-y divide-line rounded-card border border-line bg-white">
              {list.data.items.map((a) => (
                <li key={a.id} className="flex flex-col gap-1 px-4 py-3">
                  <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
                    <Link
                      to="/finance/adjustments/$adjustmentId"
                      params={{ adjustmentId: a.id }}
                      className="font-mono text-sm font-semibold"
                    >
                      {a.code}
                    </Link>
                    <span className="font-semibold tabular-nums">KES {amount(a.total)}</span>
                  </div>
                  <p className="text-sm">{a.description}</p>
                  <div className="flex flex-wrap items-center gap-2 text-sm text-ink-subtle">
                    <Pill tone={ADJUSTMENT_STATUS_TONE[a.status]}>
                      {ADJUSTMENT_STATUS_LABEL[a.status]}
                    </Pill>
                    <span>
                      {formatDate(a.date)} · {a.branch_name} · by {a.created_by_name}
                    </span>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </FinanceShell>
  );
}
