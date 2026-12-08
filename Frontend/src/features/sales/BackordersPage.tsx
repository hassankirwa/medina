//! Backorders (design O6): confirmed order lines waiting for stock at the branches where the
//! user confirms orders, oldest first. "Allocate now" reserves what is free now (earliest expiry
//! first) and moves the line back into its order; "Cancel…" stops the wait with a reason.
//! Filters (text, branch, stock arrived) live in the URL. Incoming stock (transfers, purchase
//! orders) is not listed yet: the API gives what is free now.

import { Link, useNavigate } from "@tanstack/react-router";
import { PackageSearch } from "lucide-react";
import { useState } from "react";
import type { ApiError } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { newIdempotencyKey } from "../../lib/idempotency";
import { useIsPhone } from "../../lib/useMediaQuery";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useAllocateLine, useBackorders, useCancelLine, type Backorder } from "./api";
import { filterBackorders, ORDER_ERROR, salesAccess, type BackordersSearch } from "./orders";
import { ReasonDialog } from "./parts";
import { SalesShell } from "./SalesShell";

const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

const rowKey = (b: Backorder) => `${b.order_id}:${b.line_no}`;

export function BackordersPage(search: BackordersSearch) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const navigate = useNavigate();
  const phone = useIsPhone();
  const list = useBackorders(search.branch);
  const allocate = useAllocateLine();
  const cancel = useCancelLine();
  const [errors, setErrors] = useState<Record<string, ApiError>>({});
  const [done, setDone] = useState<string | null>(null);
  const [cancelling, setCancelling] = useState<Backorder | null>(null);
  // One key per intent: a retry of the same allocation or cancel replays.
  const [keys] = useState(() => new Map<string, string>());
  const keyFor = (intent: string) => {
    if (!keys.has(intent)) keys.set(intent, newIdempotencyKey());
    return keys.get(intent)!;
  };
  const go = (next: BackordersSearch) =>
    void navigate({ to: "/sales/backorders", search: { ...search, ...next }, replace: true });
  const branches = me.branches
    .filter((b) => b.branch.active && b.permissions.includes("sales.order.confirm"))
    .map((b) => b.branch);
  const branchName = (id: string) =>
    me.branches.find((b) => b.branch.id === id)?.branch.name ?? "—";
  const rows = filterBackorders(list.data ?? [], search);

  const onAllocate = (b: Backorder) => {
    const intent = `allocate:${rowKey(b)}:${b.order_version}`;
    setDone(null);
    allocate.mutate(
      {
        orderId: b.order_id,
        lineNo: b.line_no,
        expected_version: b.order_version,
        key: keyFor(intent),
      },
      {
        onSuccess: (o) => {
          keys.delete(intent);
          setErrors((x) => {
            const next = { ...x };
            delete next[rowKey(b)];
            return next;
          });
          const line = o.lines.find((l) => l.line_no === b.line_no);
          setDone(
            `${o.reference}: ${line?.reserved_quantity ?? 0} ${b.unit_code} ${b.sku_label} reserved${
              line?.backordered_quantity ? `, ${line.backordered_quantity} still waiting` : ""
            }.`,
          );
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) keys.delete(intent);
          setErrors((x) => ({ ...x, [rowKey(b)]: e }));
        },
      },
    );
  };

  const onCancel = (reason: string) => {
    const b = cancelling;
    if (!b) return;
    const intent = `cancel:${rowKey(b)}:${b.order_version}`;
    cancel.mutate(
      {
        orderId: b.order_id,
        key: keyFor(intent),
        body: { expected_version: b.order_version, line_no: b.line_no, reason },
      },
      {
        onSuccess: (o) => {
          keys.delete(intent);
          setCancelling(null);
          setDone(`${o.reference} line ${b.line_no}: the wait is cancelled.`);
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) keys.delete(intent);
        },
      },
    );
  };

  const actions = (b: Backorder) => (
    <div className="flex flex-wrap gap-2">
      <button
        type="button"
        className="btn btn-primary min-h-9 px-3 text-sm"
        disabled={allocate.isPending || b.available_units === 0}
        title={b.available_units === 0 ? "No stock is free for this line yet." : undefined}
        aria-label={`Allocate now: ${b.order_reference} line ${b.line_no}`}
        onClick={() => onAllocate(b)}
      >
        Allocate now
      </button>
      <button
        type="button"
        className="btn btn-outline min-h-9 px-3 text-sm"
        aria-label={`Cancel the wait: ${b.order_reference} line ${b.line_no}`}
        onClick={() => {
          cancel.reset();
          setCancelling(b);
        }}
      >
        Cancel…
      </button>
    </div>
  );

  const free = (b: Backorder) =>
    b.available_units > 0 ? (
      <span className="font-semibold text-success">
        {b.available_units} {b.unit_code} free now
      </span>
    ) : (
      <span className="text-ink-subtle">Not yet</span>
    );

  return (
    <SalesShell tab="backorders" crumbs={[{ label: "Backorders" }]}>
      <div className="mx-auto max-w-6xl space-y-5">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Backorders</h1>
          <p className="mt-1">
            Lines waiting for stock. Allocate now reserves the earliest-expiry batch and moves the
            line back into its order; cancel asks for a reason.
          </p>
        </header>

        {!access.backorders ? (
          <p className="glass px-5 py-5">
            Backorders are handled by those who confirm orders at a branch.
          </p>
        ) : (
          <>
            <form
              role="search"
              aria-label="Backorder filters"
              className="flex flex-wrap items-center gap-2.5"
              onSubmit={(e) => e.preventDefault()}
            >
              <input
                type="search"
                aria-label="Customer, product or order"
                placeholder="Customer, product or order"
                defaultValue={search.q ?? ""}
                onChange={(e) => go({ q: e.target.value || undefined })}
                className={`${select} basis-64`}
              />
              {branches.length > 1 && (
                <select
                  aria-label="Branch"
                  className={select}
                  value={search.branch ?? ""}
                  onChange={(e) => go({ branch: e.target.value || undefined })}
                >
                  <option value="">All branches</option>
                  {branches.map((b) => (
                    <option key={b.id} value={b.id}>
                      {b.name}
                    </option>
                  ))}
                </select>
              )}
              <label className="flex min-h-11 items-center gap-2 text-sm font-semibold">
                <input
                  type="checkbox"
                  className="size-4"
                  checked={!!search.arrived}
                  onChange={(e) => go({ arrived: e.target.checked || undefined })}
                />
                Stock arrived
              </label>
            </form>

            {done && (
              <p
                role="status"
                className="rounded-control bg-success-50 px-4 py-3 text-sm text-success"
              >
                {done}
              </p>
            )}

            <section aria-labelledby="backorders-heading" className="glass px-5 py-5 sm:px-7">
              <h2 id="backorders-heading" className="flex items-center gap-2 text-xl font-bold">
                <PackageSearch aria-hidden className="size-5 text-brand-600" /> Waiting lines
              </h2>
              {list.isPending ? (
                <Loading />
              ) : list.error ? (
                <ErrorNotice error={list.error} className="mt-3" friendly={ORDER_ERROR} />
              ) : rows.length === 0 ? (
                <p className="mt-3">
                  {list.data.length ? "No backorders match these filters." : "Nothing is waiting."}
                </p>
              ) : phone ? (
                <ul className="mt-3 flex flex-col divide-y divide-line">
                  {rows.map((b) => (
                    <li
                      key={rowKey(b)}
                      data-testid="backorder"
                      className="flex flex-col gap-2 py-3"
                    >
                      <div className="flex justify-between gap-2">
                        <Link
                          to="/sales/orders/$orderId"
                          params={{ orderId: b.order_id }}
                          className="link"
                        >
                          {b.order_reference}
                        </Link>
                        <span className="tabular-nums">
                          {b.backordered_quantity} {b.unit_code}
                        </span>
                      </div>
                      <p className="text-sm">
                        {b.sku_label} · {b.customer_name}
                      </p>
                      <p className="text-sm text-ink-subtle">
                        Since {formatDate(b.backordered_at)} · {branchName(b.site_id)} · {free(b)}
                      </p>
                      {errors[rowKey(b)] && (
                        <ErrorNotice error={errors[rowKey(b)]} friendly={ALLOCATE_ERROR} />
                      )}
                      {actions(b)}
                    </li>
                  ))}
                </ul>
              ) : (
                <div className="relative mt-3 overflow-x-auto rounded-control border border-line">
                  <table className="w-full min-w-[56rem] border-collapse text-sm">
                    <caption className="sr-only">Order lines waiting for stock</caption>
                    <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
                      <tr>
                        <th scope="col" className="px-3 py-2">
                          Order
                        </th>
                        <th scope="col" className="px-3 py-2">
                          Customer
                        </th>
                        <th scope="col" className="px-3 py-2">
                          Product
                        </th>
                        <th scope="col" className="px-3 py-2 text-right">
                          Qty waiting
                        </th>
                        <th scope="col" className="px-3 py-2">
                          Waiting since
                        </th>
                        <th scope="col" className="px-3 py-2">
                          Stock
                        </th>
                        <th scope="col" className="px-3 py-2">
                          Branch
                        </th>
                        <th scope="col" className="px-3 py-2">
                          <span className="sr-only">Actions</span>
                        </th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-line">
                      {rows.map((b) => (
                        <tr key={rowKey(b)} data-testid="backorder" className="align-top">
                          <td className="px-3 py-2.5">
                            <Link
                              to="/sales/orders/$orderId"
                              params={{ orderId: b.order_id }}
                              className="link"
                            >
                              {b.order_reference}
                            </Link>
                          </td>
                          <td className="px-3 py-2.5">{b.customer_name}</td>
                          <td className="px-3 py-2.5">
                            {b.sku_label}
                            <span className="block text-xs text-ink-subtle">{b.stock_code}</span>
                          </td>
                          <td className="px-3 py-2.5 text-right tabular-nums">
                            {b.backordered_quantity} {b.unit_code}
                          </td>
                          <td className="px-3 py-2.5">{formatDate(b.backordered_at)}</td>
                          <td className="px-3 py-2.5">{free(b)}</td>
                          <td className="px-3 py-2.5">{branchName(b.site_id)}</td>
                          <td className="px-3 py-2.5">
                            {actions(b)}
                            {errors[rowKey(b)] && (
                              <ErrorNotice
                                error={errors[rowKey(b)]}
                                className="mt-2"
                                friendly={ALLOCATE_ERROR}
                              />
                            )}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </section>
          </>
        )}
      </div>

      {cancelling && (
        <ReasonDialog
          title={`Cancel the wait: ${cancelling.order_reference} line ${cancelling.line_no}`}
          description={`${cancelling.backordered_quantity} ${cancelling.unit_code} ${cancelling.sku_label} for ${cancelling.customer_name} stop waiting.`}
          action="Cancel the line"
          pending={cancel.isPending}
          error={cancel.error}
          onSubmit={onCancel}
          onClose={() => setCancelling(null)}
        />
      )}
    </SalesShell>
  );
}

const ALLOCATE_ERROR: Record<string, string> = {
  ...ORDER_ERROR,
  INSUFFICIENT_STOCK: "No stock is free for this line yet.",
  VERSION_CONFLICT: "The order changed since this list loaded. The list has been refreshed.",
};
