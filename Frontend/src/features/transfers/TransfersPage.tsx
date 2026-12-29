//! Stock transfers (/inventory/transfers?status=&branch=&short=): main warehouse to
//! branch, newest first, for anyone holding a transfer permission or stock read at
//! either end. Filters live in the URL. A branch that may request starts a new one.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowRight, ChevronRight, Plus, Truck } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, SelectField } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import { InventoryShell } from "../inventory/InventoryShell";
import { branchesWith } from "../products/stockAdjust";
import { formatDate } from "../products/stockLabels";
import { useTransfers, type TransferStatus } from "./api";
import {
  STATUS_LABEL,
  STATUS_TONE,
  TRANSFER_STATUSES,
  TRANSFER_ERROR,
  transferSites,
} from "./labels";

export interface TransfersSearch {
  status?: TransferStatus;
  branch?: string;
  short?: boolean;
}

const PAGE = 50;

export function TransfersPage(search: TransfersSearch) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const sites = transferSites(me);
  const requestAt = branchesWith(me, "transfers.request").filter((b) => b.kind === "branch");
  const [limit, setLimit] = useState(PAGE);
  const list = useTransfers({
    status: search.status,
    branch_id: search.branch,
    open_short: search.short,
    limit,
  });
  const crumbs = [{ label: "Transfers" }];

  if (sites.length === 0) {
    return (
      <InventoryShell tab="transfers" crumbs={crumbs}>
        <NoAccess what="transfers" />
      </InventoryShell>
    );
  }
  const go = (next: TransfersSearch) => {
    setLimit(PAGE);
    void navigate({ to: "/inventory/transfers", search: { ...search, ...next } });
  };
  const items = list.data?.items ?? [];

  return (
    <InventoryShell tab="transfers" crumbs={crumbs}>
      <div className="space-y-6">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Stock transfers</h1>
            <p className="mt-1">
              Stock sent from the main warehouse to branches. Internal transfers, not sales.
            </p>
          </div>
          {requestAt.length > 0 && (
            <Link to="/inventory/transfers/new" className="btn btn-primary">
              <Plus aria-hidden className="size-4" /> New transfer
            </Link>
          )}
        </header>

        <section aria-label="Filters" className="glass flex flex-wrap items-end gap-4 px-5 py-4">
          <SelectField
            label="Status"
            className="w-full sm:w-56"
            value={search.status ?? ""}
            options={[
              { value: "", label: "Any status" },
              ...TRANSFER_STATUSES.map((s) => ({ value: s, label: STATUS_LABEL[s] })),
            ]}
            onChange={(v) => go({ status: v ? (v as TransferStatus) : undefined })}
          />
          {sites.length > 1 && (
            <SelectField
              label="Site"
              className="w-full sm:w-64"
              value={search.branch ?? ""}
              options={[
                { value: "", label: "Every site" },
                ...sites.map((b) => ({ value: b.id, label: b.name })),
              ]}
              onChange={(v) => go({ branch: v || undefined })}
            />
          )}
          <CheckboxField
            label="Short not yet settled"
            checked={!!search.short}
            onChange={(v) => go({ short: v || undefined })}
          />
        </section>

        <section aria-labelledby="transfers-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="transfers-heading" className="flex items-center gap-2 text-xl font-bold">
            <Truck aria-hidden className="size-5 text-brand-600" /> Transfers
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={TRANSFER_ERROR} />
          ) : items.length === 0 ? (
            <p className="mt-3">
              {search.status || search.branch || search.short
                ? "No transfer matches these filters."
                : "No transfers yet."}
            </p>
          ) : (
            <>
              <div className="mt-3 overflow-x-auto rounded-control border border-line">
                <table className="w-full min-w-[44rem] border-collapse text-sm">
                  <caption className="sr-only">Stock transfers, newest first</caption>
                  <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
                    <tr>
                      <th scope="col" className="px-3 py-2">
                        Transfer
                      </th>
                      <th scope="col" className="px-3 py-2">
                        Route
                      </th>
                      <th scope="col" className="px-3 py-2 text-right">
                        Lines
                      </th>
                      <th scope="col" className="px-3 py-2">
                        Status
                      </th>
                      <th scope="col" className="px-3 py-2">
                        Requested
                      </th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-line">
                    {items.map((t) => (
                      // The whole row opens the transfer: the link's ::after covers it.
                      <tr
                        key={t.id}
                        data-testid="transfer-row"
                        className="relative cursor-pointer focus-within:bg-brand-50/60 hover:bg-brand-50/60"
                      >
                        <td className="px-3 py-2.5">
                          <Link
                            to="/inventory/transfers/$transferId"
                            params={{ transferId: t.id }}
                            className="inline-flex items-center gap-1 font-semibold text-brand-700 underline underline-offset-2 after:absolute after:inset-0"
                          >
                            {t.reference}
                            <ChevronRight aria-hidden className="size-4" />
                          </Link>
                        </td>
                        <td className="px-3 py-2.5">
                          <span className="inline-flex items-center gap-1.5">
                            {t.from_branch.name}
                            <ArrowRight aria-label="to" className="size-3.5 text-brand-600" />
                            {t.to_branch.name}
                          </span>
                        </td>
                        <td className="px-3 py-2.5 text-right tabular-nums">{t.line_count}</td>
                        <td className="px-3 py-2.5">
                          <span
                            className={clsx("chip px-2.5 py-0.5 text-xs", STATUS_TONE[t.status])}
                          >
                            {STATUS_LABEL[t.status]}
                          </span>
                          {t.open_short > 0 && (
                            <span className="chip ml-1.5 bg-danger-50 px-2.5 py-0.5 text-xs text-danger">
                              {t.open_short} short
                            </span>
                          )}
                        </td>
                        <td className="px-3 py-2.5 whitespace-nowrap">
                          {formatDate(t.created_at.slice(0, 10))} · {t.created_by_name}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              {list.data?.next_before != null && limit < 200 && (
                <button
                  type="button"
                  className="btn btn-outline mt-3 w-full sm:w-auto"
                  disabled={list.isFetching}
                  onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
                >
                  {list.isFetching ? "Loading…" : "Show older"}
                </button>
              )}
            </>
          )}
        </section>
      </div>
    </InventoryShell>
  );
}
