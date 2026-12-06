//! Products → Price lists (/products/price-lists?status=&q=): price change
//! requests by status for finance and approvers, and the organization's
//! current price list (wholesale and retail per sale unit, with cost and
//! margin for cost readers, BD-43). Branch and customer price lists arrive
//! with Customers / Sales.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Search, Settings2 } from "lucide-react";
import { useState, type ReactNode } from "react";
import { inputClass } from "../../components/Form";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { formatDateTime } from "./labels";
import { usePriceChanges, useSkuPrices, type SkuPrices } from "./pricingApi";
import {
  CHANGE_STATUS_TONE,
  CHANGE_TABS,
  type ChangeTab,
  type PriceListsSearch,
  LEVEL_LABEL,
  changeStatusLabel,
  priceChangeNumber,
  usePricingAccess,
} from "./pricingLabels";
import { formatMoney, formatPercent } from "./pricingMath";
import { Loading, NoAccess, PhasePlaceholder, ProductsShell } from "./ProductsShell";
import { useProductList, type ProductSkuSummary } from "./stockApi";
import { formatDate, localToday } from "./stockLabels";

export function PriceListsPage({ status, q }: PriceListsSearch) {
  const access = usePricingAccess();
  if (!access.prices) {
    return (
      <ProductsShell tab="prices" crumbs={[{ label: "Price lists" }]}>
        <NoAccess what="price lists" />
      </ProductsShell>
    );
  }
  return (
    <ProductsShell tab="prices" crumbs={[{ label: "Price lists" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-6">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Price lists</h1>
            <p className="mt-1">
              Selling prices per sale unit, excluding VAT. A price changes only through an approved
              price change request.
            </p>
          </div>
          {access.changes && (
            <Link to="/products/price-lists/settings" className="btn btn-outline shrink-0">
              <Settings2 aria-hidden className="size-5" /> Pricing settings
            </Link>
          )}
        </header>
        {access.changes && <PriceChanges tab={status ?? "submitted"} q={q} />}
        <CurrentPriceList q={q} status={status} />
      </div>
    </ProductsShell>
  );
}

const PAGE = 20;

function PriceChanges({ tab, q }: { tab: ChangeTab; q?: string }) {
  const [limit, setLimit] = useState(PAGE);
  const changes = usePriceChanges({ ...(tab === "all" ? {} : { status: tab }), limit });
  const today = localToday();
  const items = changes.data?.items ?? [];
  const label = CHANGE_TABS.find((t) => t.tab === tab)?.label ?? "";
  return (
    <section
      aria-labelledby="changes-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-col gap-1">
        <h2 id="changes-heading" className="text-xl font-bold">
          Price changes
        </h2>
        <p className="text-sm">
          New requests start from a product&apos;s page: open it and choose Change price.
        </p>
      </div>
      <nav aria-label="Price change status" className="min-w-0">
        <ul className="flex gap-1.5 overflow-x-auto pb-1">
          {CHANGE_TABS.map((t) => (
            <li key={t.tab} className="shrink-0">
              <Link
                to="/products/price-lists"
                search={{ status: t.tab === "submitted" ? undefined : t.tab, q }}
                replace
                aria-current={t.tab === tab ? "page" : undefined}
                className={clsx(
                  "inline-flex min-h-9 items-center rounded-full px-3.5 text-sm font-semibold whitespace-nowrap",
                  t.tab === tab
                    ? "bg-brand-600 text-white"
                    : "bg-white/70 text-ink hover:text-brand-700",
                )}
              >
                {t.label}
              </Link>
            </li>
          ))}
        </ul>
      </nav>
      {changes.isPending ? (
        <Loading />
      ) : changes.error ? (
        <ErrorNotice error={changes.error} />
      ) : items.length === 0 ? (
        <p>
          {tab === "all" ? "No price change requests yet." : `Nothing in ${label.toLowerCase()}.`}
        </p>
      ) : (
        <>
          <ul aria-label="Price change requests" className="flex flex-col divide-y divide-line">
            {items.map((c) => (
              <li key={c.id}>
                <Link
                  to="/products/price-changes/$priceChangeId"
                  params={{ priceChangeId: c.id }}
                  className="grid gap-1 py-3 text-ink hover:text-brand-700 sm:grid-cols-[7rem_minmax(0,1fr)_auto] sm:items-center sm:gap-4"
                >
                  <span className="font-bold">{priceChangeNumber(c.number)}</span>
                  <span className="min-w-0">
                    <span className="block font-semibold break-words">{c.product_label}</span>
                    <span className="block text-sm text-ink-subtle">
                      {c.stock_code} · {c.line_count} {c.line_count === 1 ? "price" : "prices"} ·
                      effective {formatDate(c.effective_from)} · by {c.created_by_name},{" "}
                      {formatDateTime(c.created_at)}
                    </span>
                  </span>
                  <span
                    className={clsx(
                      "chip w-fit px-2.5 py-0.5 text-xs",
                      CHANGE_STATUS_TONE[c.status],
                    )}
                  >
                    {changeStatusLabel(c, today)}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
          {changes.data?.next_before != null && limit < 200 && (
            <button
              type="button"
              className="btn btn-outline w-full sm:w-auto"
              disabled={changes.isFetching}
              onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
            >
              {changes.isFetching ? "Loading…" : "Show older"}
            </button>
          )}
        </>
      )}
    </section>
  );
}

/** Quote-only readers see prices at their branch; finance reads the organization's list. */
function useReadBranch(): string | null {
  const me = useCurrentMe();
  const access = usePricingAccess();
  if (access.changes) return null;
  const quoting = me.branches.filter((b) => b.permissions.includes("pricing.quote"));
  return (
    quoting.find((b) => b.branch.id === me.working_branch_id)?.branch.id ??
    quoting[0]?.branch.id ??
    null
  );
}

function CurrentPriceList({ q, status }: { q?: string; status?: ChangeTab }) {
  const navigate = useNavigate();
  const access = usePricingAccess();
  const [text, setText] = useState(q ?? "");
  const [limit, setLimit] = useState(PAGE);
  const list = useProductList({ q: q || undefined, limit });
  const branchId = useReadBranch();
  const rows = (list.data?.items ?? []).flatMap((p) =>
    p.skus.map((s) => ({ product: p.display_label, productId: p.id, sku: s })),
  );
  const cols = access.cost
    ? "sm:grid-cols-[minmax(0,2fr)_5rem_minmax(5rem,1fr)_minmax(5rem,1fr)_minmax(5rem,1fr)_minmax(6rem,1fr)]"
    : "sm:grid-cols-[minmax(0,2fr)_5rem_minmax(5rem,1fr)_minmax(5rem,1fr)]";

  return (
    <section aria-labelledby="list-heading" className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <div className="flex flex-col gap-1">
        <h2 id="list-heading" className="text-xl font-bold">
          Current price list
        </h2>
        <p className="text-sm">
          Prices in force today{access.cost ? ", with average cost and gross margin" : ""}. All
          amounts in KES, excluding VAT.
        </p>
      </div>
      <form
        role="search"
        className="relative"
        onSubmit={(e) => {
          e.preventDefault();
          setLimit(PAGE);
          void navigate({
            to: "/products/price-lists",
            search: { status, q: text.trim() || undefined },
            replace: true,
          });
        }}
      >
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
        />
        <input
          type="search"
          aria-label="Search the price list"
          placeholder="Name or stock code, then Enter"
          className={`${inputClass} pl-9`}
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
      </form>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} />
      ) : rows.length === 0 ? (
        <p>{q ? "No approved product matches." : "No approved product with a SKU yet."}</p>
      ) : (
        <>
          <div
            aria-hidden
            className={clsx(
              "hidden gap-3 rounded-control bg-brand-50/70 px-3 py-2 text-xs font-semibold text-ink-subtle sm:grid",
              cols,
            )}
          >
            <span>SKU</span>
            <span>Unit</span>
            <span className="text-right">Wholesale</span>
            <span className="text-right">Retail</span>
            {access.cost && <span className="text-right">Cost</span>}
            {access.cost && <span className="text-right">Margin W / R</span>}
          </div>
          <ul
            aria-label="Price list"
            className="flex flex-col gap-2 sm:gap-0 sm:divide-y sm:divide-line"
          >
            {rows.map((r) => (
              <PriceListSku
                key={r.sku.id}
                product={r.product}
                productId={r.productId}
                sku={r.sku}
                branchId={branchId}
                cols={cols}
                showCost={access.cost}
              />
            ))}
          </ul>
          {list.data?.next_cursor != null && limit < 200 && (
            <button
              type="button"
              className="btn btn-outline w-full sm:w-auto"
              disabled={list.isFetching}
              onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
            >
              {list.isFetching ? "Loading…" : "Show more"}
            </button>
          )}
        </>
      )}
      <PhasePlaceholder
        title="Branch and customer price lists"
        note="Arrive with Customers / Sales: agreed prices per customer and quotations."
      />
    </section>
  );
}

interface UnitPrices {
  unit: string;
  wholesale: SkuPrices["in_force"][number] | undefined;
  retail: SkuPrices["in_force"][number] | undefined;
}

function unitsOf(p: SkuPrices): UnitPrices[] {
  const codes = [...new Set(p.in_force.map((x) => x.unit_code))];
  return codes
    .map((unit) => ({
      unit,
      wholesale: p.in_force.find((x) => x.level === "wholesale" && x.unit_code === unit),
      retail: p.in_force.find((x) => x.level === "retail" && x.unit_code === unit),
    }))
    .sort(
      (a, b) => (b.wholesale ?? b.retail)!.base_quantity - (a.wholesale ?? a.retail)!.base_quantity,
    );
}

function PriceListSku({
  product,
  productId,
  sku,
  branchId,
  cols,
  showCost,
}: {
  product: string;
  productId: string;
  sku: ProductSkuSummary;
  branchId: string | null;
  cols: string;
  showCost: boolean;
}) {
  const prices = useSkuPrices(sku.id, branchId);
  const name = (
    <Link
      to="/products/p/$productId"
      params={{ productId }}
      search={{ tab: "pricing" }}
      className="min-w-0 font-semibold break-words text-ink hover:text-brand-700"
    >
      {product}
      <span className="block text-xs font-normal text-ink-subtle">
        {sku.stock_code} · {sku.presentation}
      </span>
    </Link>
  );
  const shell =
    "rounded-control border border-line bg-white/70 px-3 py-3 sm:rounded-none sm:border-0 sm:bg-transparent";
  if (prices.isPending || prices.error || unitsOf(prices.data).length === 0) {
    return (
      <li className={clsx(shell, "grid gap-1 sm:items-center sm:gap-3", cols)}>
        {name}
        <span className="text-sm text-ink-subtle sm:col-span-5">
          {prices.isPending
            ? "Loading prices…"
            : prices.error
              ? prices.error.message
              : "No price yet"}
        </span>
      </li>
    );
  }
  const units = unitsOf(prices.data);
  return (
    <li className={clsx(shell, "flex flex-col gap-2")}>
      {units.map((u, i) => (
        <div
          key={u.unit}
          className={clsx("grid grid-cols-2 gap-x-3 gap-y-1 sm:items-center", cols)}
        >
          <div className="col-span-2 sm:col-span-1">{i === 0 ? name : null}</div>
          <Cell label="Unit" left>
            per {u.unit}
          </Cell>
          <Cell label={LEVEL_LABEL.wholesale}>{formatMoney(u.wholesale?.price)}</Cell>
          <Cell label={LEVEL_LABEL.retail}>{formatMoney(u.retail?.price)}</Cell>
          {showCost && (
            <Cell label="Cost">
              {formatMoney((u.wholesale ?? u.retail)?.figures?.unit_cost ?? null)}
            </Cell>
          )}
          {showCost && (
            <Cell label="Margin W / R">
              <Margin
                v={u.wholesale?.figures?.margin_percent}
                flagged={u.wholesale?.figures?.margin_flagged}
              />{" "}
              /{" "}
              <Margin
                v={u.retail?.figures?.margin_percent}
                flagged={u.retail?.figures?.margin_flagged}
              />
            </Cell>
          )}
        </div>
      ))}
    </li>
  );
}

function Margin({ v, flagged }: { v?: string | null; flagged?: boolean | null }) {
  return (
    <span className={clsx(flagged && "font-semibold text-warning")}>
      {formatPercent(v)}
      {flagged && <span className="sr-only"> (below the margin flag)</span>}
    </span>
  );
}

function Cell({ label, left, children }: { label: string; left?: boolean; children: ReactNode }) {
  return (
    <div className={clsx("flex flex-col text-sm tabular-nums", !left && "sm:text-right")}>
      <span className="text-xs font-semibold text-ink-subtle sm:hidden">{label}</span>
      <span>{children}</span>
    </div>
  );
}
