//! Products catalogue (design 1, Main): summary cards, status tabs, search and
//! filters held in the URL, and a table of approved products with stock over the
//! branches the user reads, the nearest expiry and the stock status. With
//! pricing access each SKU shows its wholesale price; cost readers (BD-43) also
//! see its cost, margin (flagged under the settings' threshold) and the stock
//! value at weighted-average cost.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import {
  ChevronLeft,
  ChevronRight,
  Download,
  PackageSearch,
  Plus,
  Search,
  Upload,
} from "lucide-react";
import { useEffect, useEffectEvent, useRef, useState, type ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "./access";
import { formatQty, humanize } from "./labels";
import { formatKes, formatKesCompact } from "./priceMath";
import { usePricingSettings, type PricingValues } from "./pricingReads";
import { MarginText } from "./pricingParts";
import { Loading, ProductsShell, StatusBadge } from "./ProductsShell";
import {
  useProductCategories,
  useProductList,
  useProductsOverview,
  type ProductListItem,
  type ProductsOverview,
  type ProductSkuSummary,
} from "./stockApi";
import {
  EXPIRY_TEXT_TONE,
  PRODUCT_STOCK_BAR,
  PRODUCT_STOCK_LABEL,
  PRODUCT_STOCK_TONE,
  SCHEDULE_SHORT,
  SCHEDULE_TONE,
  STOCK_FILTERS,
  daysUntil,
  expiryBand,
  formatDate,
  listFilterFor,
  pageRange,
  sellableShare,
  type CatalogueSearch,
  type CatalogueView,
} from "./stockLabels";

const PAGE_SIZE = 50;

export function ProductBrowserPage({ search }: { search: CatalogueSearch }) {
  const access = useCatalogueAccess();
  const navigate = useNavigate();
  const go = (next: CatalogueSearch) => {
    void navigate({ to: "/products", search: clean(next), replace: true });
  };

  return (
    <ProductsShell tab="browse">
      <div className="flex flex-col gap-5">
        <div className="flex flex-wrap items-end gap-3">
          <div className="min-w-0 flex-1 basis-72">
            <h1 className="text-3xl font-extrabold tracking-tight">Products</h1>
            <p className="mt-1">Catalogue, stock across branches and expiry in one place.</p>
          </div>
          <div className="flex flex-wrap gap-2">
            {access.importStage && (
              <Link to="/products/import" className="btn btn-outline">
                <Upload aria-hidden className="size-4" /> Import CSV
              </Link>
            )}
            <button
              type="button"
              disabled
              className="btn btn-outline"
              title="Export arrives in a later release"
            >
              <Download aria-hidden className="size-4" /> Export
            </button>
            {access.draft && (
              <Link to="/products/new" className="btn btn-primary">
                <Plus aria-hidden className="size-5" /> New product
              </Link>
            )}
          </div>
        </div>

        <SummaryCards branch={search.branch} />

        <section aria-label="Product list" className="flex min-w-0 flex-col gap-4">
          <ViewTabs search={search} go={go} />
          <Filters search={search} go={go} />
          <ProductTable key={JSON.stringify(listFilterFor(search))} search={search} go={go} />
        </section>
      </div>
    </ProductsShell>
  );
}

function clean(s: CatalogueSearch): CatalogueSearch {
  const out: CatalogueSearch = {};
  for (const [k, v] of Object.entries(s)) if (v) (out as Record<string, unknown>)[k] = v;
  return out;
}

// ------------------------------------------------------------------ cards

function SummaryCards({ branch }: { branch?: string }) {
  const access = useCatalogueAccess();
  const overview = useProductsOverview(branch);
  if (overview.error) return <ErrorNotice error={overview.error} />;
  const o = overview.data;
  const s = o?.stock;
  // Batch counts are null without batch access (expiry detail), never zero.
  const expiring =
    s?.expiring_within_30_days != null && s.expiring_in_31_to_90_days != null
      ? s.expiring_within_30_days + s.expiring_in_31_to_90_days
      : null;
  return (
    <ul
      aria-label="Summary"
      className="grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-line bg-line lg:grid-cols-5"
      aria-busy={overview.isPending}
    >
      <Card label="Active products" value={o ? formatQty(o.active_products) : null}>
        {o &&
          `across ${formatQty(o.categories_in_use)} ${o.categories_in_use === 1 ? "category" : "categories"}`}
      </Card>
      <Card
        label="Below reorder level"
        value={s ? formatQty(s.below_reorder) : null}
        tone={s && s.below_reorder > 0 ? "text-warning" : undefined}
      >
        <StockNote o={o} stock={access.stock}>
          <Link to="/products" search={{ view: "low", branch }} className="link text-xs">
            Show them →
          </Link>
        </StockNote>
      </Card>
      <Card
        label="Out of stock"
        value={s ? formatQty(s.out_of_stock) : null}
        tone={s && s.out_of_stock > 0 ? "text-danger" : undefined}
      >
        <StockNote o={o} stock={access.stock}>
          {s && `${formatQty(s.without_sku)} more without a SKU`}
        </StockNote>
      </Card>
      <Card
        label="Batches expiring ≤ 90 days"
        value={expiring != null ? formatQty(expiring) : null}
        tone={expiring ? "text-warning" : undefined}
      >
        <StockNote o={o} stock={access.stock}>
          {s && s.expired_batches == null && "Needs batch access"}
          {s && s.expired_batches != null && (
            <>
              {formatQty(s.expired_batches)} expired · {formatQty(s.quarantine_batches ?? 0)} in
              quarantine
              {access.batches && (
                <>
                  {" · "}
                  <Link to="/inventory/batches" className="link">
                    Review batches →
                  </Link>
                </>
              )}
            </>
          )}
        </StockNote>
      </Card>
      <Card
        label="Stock value (cost)"
        value={access.cost && s?.value ? formatKesCompact(s.value.stock_value) : null}
        title={access.cost && s?.value ? formatKes(s.value.stock_value) : undefined}
        className="min-[420px]:col-span-2 lg:col-span-1"
        small
      >
        {!access.cost ? (
          o && "Needs pricing access (finance)"
        ) : (
          <StockNote o={o} stock={access.stock}>
            {s?.value &&
              (s.value.skus_without_cost > 0
                ? `at average cost · ${formatQty(s.value.skus_without_cost)} ${s.value.skus_without_cost === 1 ? "SKU has" : "SKUs have"} no cost yet`
                : "at weighted-average cost, excl. VAT")}
          </StockNote>
        )}
      </Card>
    </ul>
  );
}

function StockNote({
  o,
  stock,
  children,
}: {
  o: ProductsOverview | undefined;
  stock: boolean;
  children: ReactNode;
}) {
  if (!o) return null;
  if (!stock || !o.stock) return <>Needs stock access</>;
  return <>{children}</>;
}

function Card({
  label,
  value,
  tone,
  title,
  className,
  small,
  children,
}: {
  label: string;
  value: string | null;
  tone?: string;
  title?: string;
  className?: string;
  /** A long figure (money): one size down, kept on one line. */
  small?: boolean;
  children?: ReactNode;
}) {
  return (
    <li
      className={clsx(
        "flex min-w-0 flex-col gap-1 bg-white px-3 py-3 max-lg:last:odd:col-span-2 sm:px-4 sm:py-4",
        className,
      )}
    >
      <span className="text-sm font-semibold">{label}</span>
      <span
        className={clsx(
          "font-extrabold text-ink",
          small ? "text-2xl whitespace-nowrap sm:py-0.5" : "text-3xl",
          tone,
        )}
        title={title}
      >
        {value ?? "—"}
      </span>
      <span className="text-xs text-ink-subtle">{children}</span>
    </li>
  );
}

// ------------------------------------------------------------------- tabs

function ViewTabs({ search, go }: { search: CatalogueSearch; go: (s: CatalogueSearch) => void }) {
  const access = useCatalogueAccess();
  const overview = useProductsOverview(search.branch);
  const o = overview.data;
  const tabs: Array<{ view?: CatalogueView; label: string; count?: number | null; show: boolean }> =
    [
      { label: "All products", count: o?.active_products, show: true },
      { view: "low", label: "Low stock", count: o?.stock?.below_reorder, show: access.stock },
      { view: "expiring", label: "Expiring soon", show: access.stock && access.batches },
      { view: "rx", label: "Prescription (Rx)", count: o?.prescription_products, show: true },
      {
        view: "inactive",
        label: "Inactive",
        count: o?.inactive_products,
        show: access.catalogueEditor,
      },
    ];
  return (
    <div
      role="radiogroup"
      aria-label="Product view"
      className="flex flex-wrap gap-1.5 border-b border-line pb-3"
    >
      {tabs
        .filter((t) => t.show)
        .map((t) => {
          const on = search.view === t.view;
          return (
            <button
              key={t.view ?? "all"}
              type="button"
              role="radio"
              aria-checked={on}
              onClick={() => go({ ...search, view: t.view })}
              className={clsx(
                "inline-flex min-h-10 items-center gap-2 rounded-control px-3.5 font-semibold transition",
                on ? "bg-brand-100 text-brand-700" : "text-ink-muted hover:bg-white/80",
              )}
            >
              {t.label}
              {t.count != null && <span className="text-xs opacity-80">{formatQty(t.count)}</span>}
            </button>
          );
        })}
    </div>
  );
}

// ---------------------------------------------------------------- filters

function Filters({ search, go }: { search: CatalogueSearch; go: (s: CatalogueSearch) => void }) {
  const me = useCurrentMe();
  const access = useCatalogueAccess();
  const categories = useProductCategories();
  const [text, setText] = useState(search.q ?? "");
  // When the URL loses its search (Clear), the box empties too.
  const [shownQ, setShownQ] = useState(search.q);
  if (search.q !== shownQ) {
    setShownQ(search.q);
    if (!search.q) setText("");
  }
  const input = useRef<HTMLInputElement>(null);
  // Reads the latest filters when the timer fires, so a filter picked meanwhile stays.
  const commit = useEffectEvent((typed: string) => {
    const q = typed.trim();
    if (q !== (search.q ?? "")) go({ ...search, q: q || undefined });
  });

  // Keep the URL in step with what's typed, so a search can be shared or reloaded.
  useEffect(() => {
    const t = setTimeout(() => commit(text), 250);
    return () => clearTimeout(t);
  }, [text]);

  // Ctrl/⌘ K jumps to search, as the design's hint says.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        input.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const stockBranches = me.branches
    .filter(
      (b) =>
        b.branch.active &&
        (b.permissions.includes("inventory.stock.read") ||
          me.organization_permissions.includes("inventory.stock.read")),
    )
    .map((b) => b.branch);

  const select =
    "min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200";

  return (
    <form
      role="search"
      className="flex flex-wrap items-center gap-2.5"
      onSubmit={(e) => {
        e.preventDefault();
        go({ ...search, q: text.trim() || undefined });
      }}
    >
      <label className="relative min-w-0 flex-1 basis-64">
        <span className="sr-only">Search products</span>
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-5 -translate-y-1/2 text-ink"
        />
        <input
          ref={input}
          type="search"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => e.key === "Escape" && setText("")}
          placeholder="Search by brand, ingredient or stock code"
          aria-label="Search products"
          className={clsx(inputClass, "pr-16 pl-10")}
        />
        <kbd className="pointer-events-none absolute top-1/2 right-3 hidden -translate-y-1/2 rounded-full bg-brand-50 px-2 py-0.5 text-xs font-semibold text-ink-muted sm:inline">
          Ctrl K
        </kbd>
      </label>
      <select
        aria-label="Category"
        className={clsx(select, "min-w-0 flex-1 basis-40 sm:flex-none")}
        value={search.category ?? ""}
        onChange={(e) => go({ ...search, category: e.target.value || undefined })}
      >
        <option value="">All categories</option>
        {(categories.data ?? []).map((c) => (
          <option key={c.id} value={c.id}>
            {c.name}
          </option>
        ))}
      </select>
      <select
        aria-label="Schedule"
        className={clsx(select, "min-w-0 flex-1 basis-32 sm:flex-none")}
        value={search.schedule ?? ""}
        disabled={search.view === "rx"}
        onChange={(e) =>
          go({ ...search, schedule: (e.target.value || undefined) as CatalogueSearch["schedule"] })
        }
      >
        <option value="">OTC &amp; Rx</option>
        <option value="otc">OTC only</option>
        <option value="rx">Rx only</option>
      </select>
      {access.stock && (
        <>
          <select
            aria-label="Location"
            className={clsx(select, "min-w-0 flex-1 basis-40 sm:flex-none")}
            value={search.branch ?? ""}
            onChange={(e) => go({ ...search, branch: e.target.value || undefined })}
          >
            <option value="">All my branches</option>
            {stockBranches.map((b) => (
              <option key={b.id} value={b.id}>
                {b.name}
              </option>
            ))}
          </select>
          <select
            aria-label="Stock"
            className={clsx(select, "min-w-0 flex-1 basis-40 sm:flex-none")}
            value={search.stock ?? ""}
            disabled={search.view === "low"}
            onChange={(e) =>
              go({ ...search, stock: (e.target.value || undefined) as CatalogueSearch["stock"] })
            }
          >
            <option value="">Any stock</option>
            {STOCK_FILTERS.map((s) => (
              <option key={s} value={s}>
                {PRODUCT_STOCK_LABEL[s]}
              </option>
            ))}
          </select>
        </>
      )}
    </form>
  );
}

// ------------------------------------------------------------------ table

function ProductTable({
  search,
  go,
}: {
  search: CatalogueSearch;
  go: (s: CatalogueSearch) => void;
}) {
  const access = useCatalogueAccess();
  const settings = usePricingSettings(access.cost);
  // Cursors of the pages seen, so Prev goes back without the API paging backwards.
  const [cursors, setCursors] = useState<Array<string | undefined>>([undefined]);
  const pageIndex = cursors.length - 1;
  const filter = { ...listFilterFor(search), limit: PAGE_SIZE, after: cursors[pageIndex] };
  const page = useProductList(filter);
  const filtered = Object.keys(clean({ ...search, view: undefined })).length > 0 || !!search.view;

  if (page.isPending) return <Loading label="Loading products…" />;
  if (page.error) return <ErrorNotice error={page.error} />;
  const { items, total, next_cursor, stock_branch_ids } = page.data;

  if (items.length === 0 && pageIndex === 0) {
    return (
      <div className="mx-auto max-w-md px-2 py-8">
        <StatusScreen
          icon={PackageSearch}
          title={filtered ? "No product matches" : "No products yet"}
        >
          {filtered ? (
            <>
              <p>
                Nothing matches these filters. Search finds word beginnings, not spelling variants.
              </p>
              <button type="button" className="btn btn-outline mt-3" onClick={() => go({})}>
                Clear search and filters
              </button>
            </>
          ) : (
            <p>Products appear here once a second person approves them.</p>
          )}
        </StatusScreen>
      </div>
    );
  }

  const showStock = access.stock && stock_branch_ids.length > 0;
  const pricing: Pricing = {
    prices: access.prices,
    cost: access.cost,
    settings: settings.data?.effective?.value ?? null,
  };
  return (
    <>
      <div
        className={clsx(
          "overflow-x-auto rounded-control border border-line bg-white/80",
          page.isFetching && "opacity-70",
        )}
      >
        <table
          className={clsx(
            "w-full border-collapse text-sm",
            access.cost
              ? "min-w-[56rem] xl:min-w-[70rem]"
              : access.prices
                ? "min-w-[50rem] xl:min-w-[64rem]"
                : "min-w-[46rem] xl:min-w-[60rem]",
          )}
        >
          <caption className="sr-only">Products</caption>
          <thead className="bg-brand-50/70 text-left text-xs font-semibold text-ink-muted">
            <tr>
              <Th>Product</Th>
              <Th className={WIDE_ONLY}>Code</Th>
              <Th className={WIDE_ONLY}>Category</Th>
              <Th>Pack</Th>
              <Th>
                Stock (
                {stock_branch_ids.length > 1
                  ? `${stock_branch_ids.length} branches`
                  : stock_branch_ids.length === 1
                    ? "1 branch"
                    : "no access"}
                )
              </Th>
              <Th>Nearest expiry</Th>
              {access.cost && <Th right>Cost</Th>}
              {access.prices && <Th right>Wholesale</Th>}
              {access.cost && <Th right>Margin</Th>}
              <Th>Status</Th>
            </tr>
          </thead>
          <tbody>
            {items.map((p) => (
              <ProductRow key={p.id} p={p} showStock={showStock} pricing={pricing} />
            ))}
          </tbody>
        </table>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-3 text-sm">
        <p>
          {pageRange(pageIndex, PAGE_SIZE, items.length, total)}{" "}
          {total === 1 ? "product" : "products"}
          {access.prices
            ? " · Prices are the wholesale list per unit, excl. VAT and customer agreements"
            : ""}
          {pricing.settings
            ? ` · margins under ${pricing.settings.margin_flag_below}% are flagged`
            : ""}
        </p>
        <div className="flex gap-2">
          <button
            type="button"
            className="btn btn-outline min-h-10 px-3"
            disabled={pageIndex === 0}
            onClick={() => setCursors((c) => c.slice(0, -1))}
          >
            <ChevronLeft aria-hidden className="size-4" /> Prev
          </button>
          <button
            type="button"
            className="btn btn-outline min-h-10 px-3"
            disabled={!next_cursor}
            onClick={() => next_cursor && setCursors((c) => [...c, next_cursor])}
          >
            Next <ChevronRight aria-hidden className="size-4" />
          </button>
        </div>
      </div>
    </>
  );
}

/** Code and Category step aside below 1280px so stock, price and status stay in view. */
const WIDE_ONLY = "hidden xl:table-cell";

function Th({
  children,
  right,
  className,
}: {
  children: ReactNode;
  right?: boolean;
  className?: string;
}) {
  return (
    <th
      className={clsx(
        "border-b border-line px-3.5 py-3 whitespace-nowrap",
        right && "text-right",
        className,
      )}
    >
      {children}
    </th>
  );
}

interface Pricing {
  prices: boolean;
  cost: boolean;
  settings: PricingValues | null;
}

/** One line per SKU, as the code and pack columns. */
function PerSku({
  skus,
  render,
}: {
  skus: ProductSkuSummary[];
  render: (s: ProductSkuSummary) => ReactNode;
}) {
  if (skus.length === 0) return <span className="text-ink-subtle">—</span>;
  return (
    <>
      {skus.map((s) => (
        <div key={s.id}>{render(s)}</div>
      ))}
    </>
  );
}

function ProductRow({
  p,
  showStock,
  pricing,
}: {
  p: ProductListItem;
  showStock: boolean;
  pricing: Pricing;
}) {
  const facts = [
    p.generic_names.join(" + "),
    p.dosage_form && humanize(p.dosage_form),
    p.brand_name ?? p.manufacturer_name,
  ].filter(Boolean);
  const days = p.nearest_expiry ? daysUntil(p.nearest_expiry) : null;
  return (
    <tr className="border-b border-line/70 align-top last:border-0 hover:bg-brand-50/40">
      <td className="max-w-[24rem] min-w-[13rem] px-3.5 py-3">
        <div className="flex flex-wrap items-center gap-1.5">
          <Link
            to="/products/p/$productId"
            params={{ productId: p.id }}
            className="font-bold text-ink hover:text-brand-700"
          >
            {p.display_label}
          </Link>
          {p.schedule && (
            <span className={clsx("chip px-2 py-0.5 text-xs", SCHEDULE_TONE[p.schedule])}>
              {SCHEDULE_SHORT[p.schedule]}
            </span>
          )}
          {p.cold_chain && (
            <span className="chip bg-info-50 px-2 py-0.5 text-xs text-brand-700">2–8 °C</span>
          )}
        </div>
        {facts.length > 0 && <p className="mt-0.5 text-xs">{facts.join(" · ")}</p>}
        {p.skus.length > 0 && (
          // The Code column is hidden on narrower screens; the code stays findable here.
          <p className="mt-0.5 font-mono text-[0.75rem] text-ink-subtle xl:hidden">
            {p.skus.map((s) => s.stock_code).join(" · ")}
          </p>
        )}
      </td>
      <td className={clsx("px-3.5 py-3 font-mono text-[0.8rem] whitespace-nowrap", WIDE_ONLY)}>
        {p.skus.length === 0 ? "—" : p.skus.map((s) => <div key={s.id}>{s.stock_code}</div>)}
      </td>
      <td className={clsx("min-w-[7rem] px-3.5 py-3", WIDE_ONLY)}>{p.category?.name ?? "—"}</td>
      <td className="px-3.5 py-3 whitespace-nowrap">
        {p.skus.length === 0 ? "—" : p.skus.map((s) => <div key={s.id}>{s.presentation}</div>)}
      </td>
      <td className="px-3.5 py-3 whitespace-nowrap">
        {!showStock || p.skus.length === 0 ? (
          <span className="text-ink-subtle">—</span>
        ) : (
          <div className="flex flex-col gap-1.5">
            {p.skus.map((s) => (
              <div key={s.id} className="flex items-center gap-2.5">
                <span
                  className="h-1.5 w-14 shrink-0 overflow-hidden rounded-full bg-line/70"
                  title={`${formatQty(s.available_to_promise ?? 0)} of ${formatQty(s.on_hand ?? 0)} on hand available to sell; ${formatQty(s.reserved ?? 0)} reserved`}
                >
                  <span
                    className={clsx(
                      "block h-full rounded-full",
                      PRODUCT_STOCK_BAR[s.stock_status ?? "out_of_stock"],
                    )}
                    style={{ width: `${sellableShare(s.available_to_promise, s.on_hand)}%` }}
                  />
                </span>
                <b className="text-ink">{formatQty(s.available_to_promise ?? 0)}</b>
                <span className="text-xs text-ink-subtle">{s.base_unit}</span>
                {(s.reserved ?? 0) > 0 && (
                  <span className="text-xs text-ink-subtle">
                    · {formatQty(s.reserved ?? 0)} reserved
                  </span>
                )}
              </div>
            ))}
          </div>
        )}
      </td>
      <td
        className={clsx(
          "px-3.5 py-3 whitespace-nowrap",
          days != null && EXPIRY_TEXT_TONE[expiryBand(days)],
        )}
      >
        {p.nearest_expiry ? formatDate(p.nearest_expiry, "month") : "—"}
      </td>
      {pricing.cost && (
        <td className="px-3.5 py-3 text-right whitespace-nowrap">
          <PerSku
            skus={p.skus}
            render={(s) =>
              s.wholesale?.unit_cost ? (
                formatKes(s.wholesale.unit_cost)
              ) : (
                <span className="text-ink-subtle" title={s.wholesale ? "No cost yet" : undefined}>
                  —
                </span>
              )
            }
          />
        </td>
      )}
      {pricing.prices && (
        <td className="px-3.5 py-3 text-right whitespace-nowrap">
          <PerSku
            skus={p.skus}
            render={(s) =>
              s.wholesale ? (
                <>
                  <b className="text-ink">{formatKes(s.wholesale.price)}</b>{" "}
                  <span className="text-xs text-ink-subtle">/{s.wholesale.unit_code}</span>
                </>
              ) : (
                <span className="text-ink-subtle">No price</span>
              )
            }
          />
        </td>
      )}
      {pricing.cost && (
        <td className="px-3.5 py-3 text-right whitespace-nowrap">
          <PerSku
            skus={p.skus}
            render={(s) => (
              <MarginText
                margin={s.wholesale?.margin_percent}
                flagged={s.wholesale?.margin_flagged === true}
              />
            )}
          />
        </td>
      )}
      <td className="px-3.5 py-3 whitespace-nowrap">
        {p.status !== "approved" ? (
          <StatusBadge status={p.status as "draft" | "in_review" | "approved" | "inactive"} />
        ) : p.stock_status ? (
          <span className={clsx("chip px-2.5 py-0.5 text-xs", PRODUCT_STOCK_TONE[p.stock_status])}>
            {PRODUCT_STOCK_LABEL[p.stock_status]}
          </span>
        ) : (
          <StatusBadge status="approved" />
        )}
      </td>
    </tr>
  );
}
