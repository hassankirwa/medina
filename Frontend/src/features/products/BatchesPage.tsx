//! Batches & expiry (products module design 3): short-dated, expired and
//! quarantined batches across the user's branches, soonest expiry first, with a
//! 12-month expiry chart by quantity and the expiry rules the system enforces.
//! Cost readers (BD-43) also see each batch's value at weighted-average cost and
//! the value of each expiry card. The tab, branch and product filters live in
//! the URL.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { CalendarClock, PackageX, X } from "lucide-react";
import { useMemo } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { useRecord, type Product } from "./api";
import {
  BATCH_VIEWS,
  daysLeft,
  expiryByMonth,
  formatExpiry,
  horizonEnd,
  nextStep,
  rowQuantity,
  TONE_CLASS,
  VIEW_LABEL,
  viewQuery,
  type BatchRow,
  type BatchView,
} from "./batches";
import { batchAccess, useBatchesUntil, useBatchPages, useProductsOverview } from "./batchesApi";
import { useCatalogueAccess } from "./access";
import { formatQty } from "./labels";
import { formatKes } from "./priceMath";
import { Loading, NoAccess } from "./ProductsShell";
import { InventoryShell } from "../inventory/InventoryShell";
import { AdjustLink } from "./stockParts";

export interface BatchesSearch {
  view?: BatchView;
  branch?: string;
  product?: string;
}

export function BatchesPage({ view = "short", branch, product }: BatchesSearch) {
  const me = useCurrentMe();
  const access = batchAccess(me);
  return (
    <InventoryShell tab="batches" crumbs={[{ label: "Batches & expiry" }]}>
      {access.batches ? (
        <Batches
          view={view}
          branch={access.batchBranches.some((b) => b.id === branch) ? branch : undefined}
          product={product}
        />
      ) : (
        <NoAccess what="batches and expiry" />
      )}
    </InventoryShell>
  );
}

function Batches({ view, branch, product }: Required<Pick<BatchesSearch, "view">> & BatchesSearch) {
  const me = useCurrentMe();
  const { batchBranches } = batchAccess(me);
  const navigate = useNavigate();
  const go = (next: BatchesSearch) => {
    const s = { view, branch, product, ...next };
    void navigate({
      to: "/inventory/batches",
      search: { ...s, view: s.view === "short" ? undefined : s.view },
      replace: true,
    });
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div className="min-w-0">
          <h1 className="text-3xl font-extrabold tracking-tight">Batches &amp; expiry</h1>
          <p className="mt-1">
            Soonest expiry first. Act on short-dated stock before it becomes a write-off.
          </p>
        </div>
        {batchBranches.length > 1 && (
          <label className="flex flex-col gap-1 text-sm font-semibold text-ink-muted sm:items-end">
            Branch
            <select
              className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink"
              value={branch ?? ""}
              onChange={(e) => go({ branch: e.target.value || undefined })}
            >
              <option value="">All my branches</option>
              {batchBranches.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>

      <Kpis branch={branch} view={view} onView={(v) => go({ view: v })} />

      <div className="flex flex-col gap-5 lg:flex-row lg:items-start">
        <section aria-label="Batches" className="glass min-w-0 flex-1 space-y-4 px-4 py-5 sm:px-6">
          <nav aria-label="Expiry filter">
            <ul className="flex flex-wrap gap-1.5">
              {BATCH_VIEWS.map((v) => (
                <li key={v}>
                  <Link
                    to="/inventory/batches"
                    search={{ view: v === "short" ? undefined : v, branch, product }}
                    replace
                    aria-current={v === view ? "page" : undefined}
                    className={clsx(
                      "inline-flex min-h-10 items-center rounded-full px-3.5 text-sm font-semibold transition",
                      v === view
                        ? "bg-gradient-to-b from-brand-500 to-brand-700 text-white"
                        : "bg-white/80 text-ink-muted ring-1 ring-line hover:bg-brand-50",
                    )}
                  >
                    {VIEW_LABEL[v]}
                  </Link>
                </li>
              ))}
            </ul>
          </nav>
          {product && (
            <ProductChip productId={product} onClear={() => go({ product: undefined })} />
          )}
          <BatchTable view={view} branch={branch} product={product} />
        </section>

        <aside className="flex w-full flex-col gap-5 lg:w-96 lg:shrink-0">
          <ExpiryChart branch={branch} product={product} />
          <ValueAtCost branch={branch} />
          <Rules />
        </aside>
      </div>
    </div>
  );
}

type StockOverview = NonNullable<ReturnType<typeof useProductsOverview>["data"]>["stock"];

const KPI: Array<{
  view: BatchView;
  label: string;
  tone: string;
  pick: (s: StockOverview) => number;
  /** Value at cost of the card's batches; cost readers only. */
  value?: (s: StockOverview) => string | null | undefined;
}> = [
  {
    view: "expired",
    label: "Expired: blocked from sale",
    tone: "text-danger",
    pick: (s) => s?.expired_batches ?? 0,
    value: (s) => s?.value?.expired_value,
  },
  {
    view: "30",
    label: "Expires in 1–30 days",
    tone: "text-warning",
    pick: (s) => s?.expiring_within_30_days ?? 0,
    value: (s) => s?.value?.expiring_within_30_days_value,
  },
  {
    view: "90",
    label: "Expires in 31–90 days",
    tone: "text-ink-muted",
    pick: (s) => s?.expiring_in_31_to_90_days ?? 0,
    value: (s) => s?.value?.expiring_in_31_to_90_days_value,
  },
  {
    view: "quarantine",
    label: "In quarantine",
    tone: "text-ink-muted",
    pick: (s) => s?.quarantine_batches ?? 0,
  },
];

function Kpis({
  branch,
  view,
  onView,
}: {
  branch?: string;
  view: BatchView;
  onView: (v: BatchView) => void;
}) {
  const overview = useProductsOverview(branch);
  if (overview.error) return <ErrorNotice error={overview.error} />;
  const stock = overview.data?.stock;
  return (
    <section aria-label="Batch counts" className="grid grid-cols-2 gap-3 lg:grid-cols-4">
      {KPI.map((k) => {
        const n = k.pick(stock);
        const value = k.value?.(stock);
        const active = view === k.view;
        return (
          <button
            key={k.view}
            type="button"
            aria-pressed={active}
            onClick={() => onView(active ? "short" : k.view)}
            className={clsx(
              "glass min-w-0 px-4 py-4 text-left transition hover:ring-2 hover:ring-brand-300",
              active && "ring-2 ring-brand-500",
            )}
          >
            <span className={clsx("block text-sm font-bold", k.tone)}>{k.label}</span>
            <span className="mt-1 block text-2xl font-extrabold text-ink sm:text-3xl">
              {overview.isPending ? "…" : stock == null ? "—" : formatQty(n)}
            </span>
            <span className="block text-xs text-ink-subtle">
              {stock == null && !overview.isPending
                ? "needs stock access"
                : n === 1
                  ? "batch"
                  : "batches"}
              {value != null && ` · ${formatKes(value)} at cost`}
            </span>
          </button>
        );
      })}
    </section>
  );
}

function ProductChip({ productId, onClear }: { productId: string; onClear: () => void }) {
  const p = useRecord<Product>("products", productId);
  return (
    <p className="flex flex-wrap items-center gap-2 text-sm">
      Product:
      <span className="chip bg-brand-50 py-0.5 text-brand-700">
        {p.data?.display_label ?? (p.error ? "Unknown product" : "…")}
        <button
          type="button"
          onClick={onClear}
          aria-label="Show every product"
          className="-mr-1 grid size-6 place-items-center rounded-full hover:bg-brand-100"
        >
          <X aria-hidden className="size-4" />
        </button>
      </span>
    </p>
  );
}

function BatchTable({
  view,
  branch,
  product,
}: {
  view: BatchView;
  branch?: string;
  product?: string;
}) {
  const access = useCatalogueAccess();
  const filter = { ...viewQuery(view), branch_id: branch, product_id: product };
  const pages = useBatchPages(filter);

  if (pages.isPending) return <Loading />;
  if (pages.error) return <ErrorNotice error={pages.error} />;
  const rows = pages.data.pages.flatMap((p) => p.items);
  if (rows.length === 0) {
    return (
      <div className="py-6">
        <StatusScreen icon={PackageX} title={`No batches: ${VIEW_LABEL[view].toLowerCase()}`}>
          <p>
            {view === "all"
              ? "No batch holds stock here yet. Batches arrive with goods receiving."
              : "Nothing in stock matches this filter."}
          </p>
        </StatusScreen>
      </div>
    );
  }
  return (
    <>
      <div
        className={clsx(
          "overflow-x-auto rounded-control border border-line bg-white/70",
          pages.isFetching && !pages.isFetchingNextPage && "opacity-70",
        )}
      >
        <table className={clsx("w-full text-sm", access.cost ? "min-w-[64rem]" : "min-w-[56rem]")}>
          <caption className="sr-only">Batches: {VIEW_LABEL[view]}</caption>
          <thead className="bg-brand-50/60 text-left text-xs tracking-wide text-ink-subtle uppercase">
            <tr>
              <th className="px-3 py-2.5">Batch</th>
              <th className="px-3 py-2.5">Product</th>
              <th className="px-3 py-2.5">Branch</th>
              <th className="px-3 py-2.5 text-right">
                {view === "quarantine" ? "In quarantine" : "On hand"}
              </th>
              <th className="px-3 py-2.5">Expiry</th>
              <th className="px-3 py-2.5">Days left</th>
              {access.cost && <th className="px-3 py-2.5 text-right">Value (cost)</th>}
              <th className="px-3 py-2.5">Next step</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {rows.map((r) => (
              <Row
                key={`${r.batch_id}:${r.location_id}`}
                row={r}
                view={view}
                showCost={access.cost}
              />
            ))}
          </tbody>
        </table>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-3 text-sm">
        <span>
          {rows.length} {rows.length === 1 ? "row" : "rows"} shown · one per batch and location
        </span>
        {pages.hasNextPage && (
          <button
            type="button"
            className="btn btn-outline"
            disabled={pages.isFetchingNextPage}
            onClick={() => void pages.fetchNextPage()}
          >
            {pages.isFetchingNextPage ? "Loading…" : "Show more"}
          </button>
        )}
      </div>
    </>
  );
}

function Row({ row: r, view, showCost }: { row: BatchRow; view: BatchView; showCost: boolean }) {
  const days = daysLeft(r);
  const step = nextStep(r);
  const q = r.quantities;
  const other = [
    q.quarantine > 0 && view !== "quarantine" && `${formatQty(q.quarantine)} quarantine`,
    q.damaged > 0 && `${formatQty(q.damaged)} damaged`,
    q.expired > 0 && `${formatQty(q.expired)} in expired`,
  ].filter(Boolean);
  return (
    <tr className="align-top">
      <td className="px-3 py-3 font-mono text-[0.8rem] whitespace-nowrap text-ink">
        {r.lot_number}
      </td>
      <td className="min-w-[16rem] px-3 py-3">
        <Link
          to="/products/p/$productId"
          params={{ productId: r.product_id }}
          className="font-bold text-ink hover:text-brand-700 hover:underline"
        >
          {r.product_label}
        </Link>
        <span className="block text-xs text-ink-subtle">{r.stock_code}</span>
      </td>
      <td className="px-3 py-3">
        <span className="block whitespace-nowrap">{r.branch_name}</span>
        <span className="block text-xs text-ink-subtle">{r.location_code}</span>
      </td>
      <td className="px-3 py-3 text-right whitespace-nowrap">
        <span className="font-bold text-ink">{formatQty(rowQuantity(r, view))}</span>{" "}
        <span className="text-xs">{r.base_unit}</span>
        {other.length > 0 && (
          <span className="block text-xs text-ink-subtle">incl. {other.join(", ")}</span>
        )}
      </td>
      <td className="px-3 py-3 whitespace-nowrap">
        {formatExpiry(r.expires_on, r.expiry_precision)}
      </td>
      <td className="px-3 py-3">
        <span
          className={clsx("chip px-2.5 py-0.5 text-xs whitespace-nowrap", TONE_CLASS[days.tone])}
        >
          {days.label}
        </span>
      </td>
      {showCost && (
        <td className="px-3 py-3 text-right whitespace-nowrap">
          {r.value_at_cost != null ? (
            <span className="font-semibold text-ink">{formatKes(r.value_at_cost)}</span>
          ) : (
            <span className="text-ink-subtle" title="No cost yet for this SKU">
              No cost
            </span>
          )}
        </td>
      )}
      <td className="px-3 py-3">
        {step.kind === "remove" ? (
          <AdjustLink productId={r.product_id} branch={r.branch_id} sku={r.sku_id} className="link">
            {step.label}
          </AdjustLink>
        ) : step.kind === "quarantine" ? (
          <Link to="/procurement/quarantine" className="link">
            {step.label}
          </Link>
        ) : (
          <span className={step.kind === "none" ? "text-ink-subtle" : ""}>{step.label}</span>
        )}
      </td>
    </tr>
  );
}

function ExpiryChart({ branch, product }: { branch?: string; product?: string }) {
  const today = useMemo(() => new Date(), []);
  const until = horizonEnd(today);
  const data = useBatchesUntil({ branch_id: branch, product_id: product }, until);
  const bars = useMemo(
    () => (data.data ? expiryByMonth(data.data.rows, today) : []),
    [data.data, today],
  );
  const max = Math.max(0, ...bars.map((b) => b.quantity));

  return (
    <section aria-labelledby="expiry-chart" className="glass px-5 py-5">
      <h2 id="expiry-chart" className="text-lg font-bold text-ink">
        Expiry over the next 12 months
      </h2>
      <p className="mt-0.5 text-sm">
        Quantity on hand by month of expiry, in base units (packs of different products added
        together).
      </p>
      {data.isPending ? (
        <Loading />
      ) : data.error ? (
        <ErrorNotice error={data.error} className="mt-3" />
      ) : max === 0 ? (
        <div className="py-4">
          <StatusScreen icon={CalendarClock} title="Nothing expires in the next 12 months" />
        </div>
      ) : (
        <>
          <ol
            aria-label="Quantity expiring by month"
            className="mt-4 flex h-36 items-end gap-1 border-b border-line"
          >
            {bars.map((b, i) => (
              <li
                key={b.key}
                className="flex h-full min-w-0 flex-1 flex-col justify-end"
                title={`${b.label} ${b.year}: ${formatQty(b.quantity)} in ${b.batches} ${b.batches === 1 ? "batch" : "batches"}`}
              >
                <span className="sr-only">
                  {b.label} {b.year}: {formatQty(b.quantity)} units in {b.batches}{" "}
                  {b.batches === 1 ? "batch" : "batches"}
                </span>
                <span
                  aria-hidden
                  className={clsx(
                    "block w-full rounded-t",
                    i === 0 ? "bg-warning" : i < 3 ? "bg-warning/50" : "bg-brand-300",
                  )}
                  style={{
                    height: b.quantity > 0 ? `${Math.max(3, (b.quantity / max) * 100)}%` : 0,
                  }}
                />
              </li>
            ))}
          </ol>
          <div aria-hidden className="mt-1.5 flex gap-1">
            {bars.map((b) => (
              <span
                key={b.key}
                className="min-w-0 flex-1 text-center text-[0.65rem] text-ink-subtle"
              >
                {b.label.slice(0, 3)}
              </span>
            ))}
          </div>
          {!data.data.complete && (
            <p className="mt-2 text-xs text-ink-subtle">
              Showing the soonest-expiring batches only: there are too many to chart them all.
            </p>
          )}
        </>
      )}
    </section>
  );
}

/** Stock and short-dated stock at weighted-average cost (BD-07), for cost readers. */
function ValueAtCost({ branch }: { branch?: string }) {
  const access = useCatalogueAccess();
  const overview = useProductsOverview(branch);
  const v = overview.data?.stock?.value;
  return (
    <section aria-labelledby="value-heading" className="glass px-5 py-5">
      <h2 id="value-heading" className="text-lg font-bold text-ink">
        Value at cost
      </h2>
      {!access.cost ? (
        <p className="mt-1 text-sm">Values at cost show to finance and price approvers only.</p>
      ) : overview.isPending ? (
        <Loading />
      ) : overview.error ? (
        <ErrorNotice error={overview.error} className="mt-3" />
      ) : !v ? (
        <p className="mt-1 text-sm">No stock to value here.</p>
      ) : (
        <>
          <dl className="mt-3 space-y-2 text-sm">
            <ValueRow label="All stock on hand" value={v.stock_value} strong />
            <ValueRow label="Expired" value={v.expired_value} tone="text-danger" />
            <ValueRow label="Expires in 1–30 days" value={v.expiring_within_30_days_value} />
            <ValueRow label="Expires in 31–90 days" value={v.expiring_in_31_to_90_days_value} />
          </dl>
          <p className="mt-3 text-xs text-ink-subtle">
            On hand in every bucket × weighted-average landed cost, excl. VAT.
            {v.skus_without_cost > 0 &&
              ` ${formatQty(v.skus_without_cost)} ${v.skus_without_cost === 1 ? "SKU holds" : "SKUs hold"} stock with no cost yet and ${v.skus_without_cost === 1 ? "is" : "are"} left out.`}
          </p>
        </>
      )}
    </section>
  );
}

function ValueRow({
  label,
  value,
  tone,
  strong,
}: {
  label: string;
  value: string | null | undefined;
  tone?: string;
  strong?: boolean;
}) {
  return (
    <div className="flex justify-between gap-3">
      <dt className="text-ink-subtle">{label}</dt>
      <dd
        className={clsx(
          "text-right font-semibold text-ink",
          strong && "text-base font-extrabold",
          tone,
        )}
      >
        {value != null ? formatKes(value) : "—"}
      </dd>
    </div>
  );
}

function Rules() {
  return (
    <section aria-labelledby="rules-heading" className="glass px-5 py-5">
      <h2 id="rules-heading" className="text-lg font-bold text-ink">
        Rules in force
      </h2>
      <ul className="mt-3 list-disc space-y-2 pl-5 text-sm">
        <li>
          Expired stock is never sellable. It drops out of available stock on its expiry date (the
          branch&apos;s local date), even before anyone moves it.
        </li>
        <li>
          Stock can&apos;t be issued from an expired batch, and expired stock can&apos;t be released
          back to available.
        </li>
        <li>An expiry printed as month and year counts from the first day of that month.</li>
        <li>The same lot arriving with a different expiry is refused, never merged.</li>
        <li>
          <span className="font-semibold text-ink">Not enforced yet:</span> picking the earliest
          expiry first (FEFO). This list puts the soonest expiry first so staff can pick by hand.
        </li>
      </ul>
      <p className="mt-3 text-xs text-ink-subtle">
        The expiry rules are working defaults until the business confirms them.
      </p>
    </section>
  );
}
