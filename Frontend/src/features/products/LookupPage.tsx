//! Mobile product lookup (products module design 7): a phone-first view for
//! warehouse and branch staff. Search the catalogue, open a product to see stock
//! by branch and the batch to pick first, and come back to recently viewed ones.
//! `q` and the open product live in the URL; the recent list in sessionStorage.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronLeft, ChevronRight, ScanLine, Search, SearchX } from "lucide-react";
import { useEffect, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { workingBranch } from "../me/access";
import {
  searchable,
  useAllRecords,
  useProductSearch,
  useRecord,
  type Product,
  type Sku,
} from "./api";
import {
  formatExpiry,
  pickFirst,
  pushRecent,
  readRecent,
  clearRecent,
  type RecentItem,
} from "./batches";
import { batchAccess, branchesWith, useSkuBatches, useSkuStock } from "./batchesApi";
import { useCatalogueAccess } from "./access";
import { formatKes } from "./priceMath";
import { useSkuPrices } from "./pricingApi";
import { headlineWholesale } from "./pricingReads";
import { formatQty, humanize } from "./labels";
import { Loading } from "./ProductsShell";
import { InventoryShell } from "../inventory/InventoryShell";
import { AdjustLink } from "./stockParts";

export interface LookupSearch {
  q?: string;
  product?: string;
}

export function LookupPage({ q = "", product }: LookupSearch) {
  const navigate = useNavigate();
  const [text, setText] = useState(q);
  const [scanNote, setScanNote] = useState(false);
  const [recent, setRecent] = useState<RecentItem[]>(() => readRecent());

  // Follow the URL when it changes from outside (back button, a recent item).
  const [urlQ, setUrlQ] = useState(q);
  if (q !== urlQ) {
    setUrlQ(q);
    setText(q);
  }

  // Keep the URL in step with what's typed, so a reload keeps the search.
  useEffect(() => {
    const t = setTimeout(() => {
      if (text !== q)
        void navigate({
          to: "/inventory/lookup",
          search: { q: text || undefined, product: undefined },
          replace: true,
        });
    }, 250);
    return () => clearTimeout(t);
  }, [text, q, navigate]);

  return (
    <InventoryShell tab="lookup" crumbs={[{ label: "Lookup" }]}>
      <div className="mx-auto flex w-full max-w-md flex-col gap-3">
        <h1 className="text-2xl font-extrabold tracking-tight">Product lookup</h1>

        <button
          type="button"
          onClick={() => setScanNote((v) => !v)}
          aria-expanded={scanNote}
          className="glass flex min-h-14 items-center gap-3 rounded-2xl border-2 border-brand-600 px-4 text-left font-bold text-ink"
        >
          <ScanLine aria-hidden className="size-6 text-brand-600" />
          Scan barcode
          <ChevronRight aria-hidden className="ml-auto size-5 text-brand-600" />
        </button>
        {scanNote && (
          <p role="status" className="rounded-control bg-info-50 px-4 py-3 text-sm">
            Camera scanning arrives with the scanner app. Type the product name for now.
          </p>
        )}

        <form
          role="search"
          onSubmit={(e) => {
            e.preventDefault();
            void navigate({
              to: "/inventory/lookup",
              search: { q: text || undefined },
              replace: true,
            });
          }}
        >
          <label className="glass flex min-h-14 items-center gap-3 rounded-2xl px-4 focus-within:ring-2 focus-within:ring-brand-400">
            <Search aria-hidden className="size-5 shrink-0 text-ink" />
            <input
              type="search"
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder="Name, generic, brand or ATC code"
              aria-label="Search products"
              className="min-w-0 flex-1 bg-transparent text-base text-ink outline-none placeholder:text-ink-subtle"
            />
          </label>
        </form>

        {product ? (
          <>
            {searchable(q) && (
              <Link
                to="/inventory/lookup"
                search={{ q }}
                replace
                className="inline-flex min-h-11 items-center gap-1 self-start font-semibold text-brand-700"
              >
                <ChevronLeft aria-hidden className="size-5" /> Back to results
              </Link>
            )}
            <ResultCard
              key={product}
              productId={product}
              onViewed={(item) => setRecent(pushRecent(item))}
            />
          </>
        ) : searchable(q) ? (
          <Hits q={q} />
        ) : (
          q.trim() !== "" && (
            <p className="text-center text-sm">Type at least two letters or digits to search.</p>
          )
        )}

        <Recent
          items={recent.filter((r) => r.productId !== product)}
          q={q}
          onClear={() => {
            clearRecent();
            setRecent([]);
          }}
        />
      </div>
    </InventoryShell>
  );
}

function Hits({ q }: { q: string }) {
  const me = useCurrentMe();
  const branch = workingBranch(me);
  const withStock = batchAccess(me).stockBranches.some((b) => b.id === branch?.id);
  const search = useProductSearch(q, withStock && branch ? branch.id : null);

  if (search.isPending) return <Loading label="Searching…" />;
  if (search.error) return <ErrorNotice error={search.error} />;
  const { items, truncated } = search.data;
  if (items.length === 0) {
    return (
      <div className="glass px-5 py-6">
        <StatusScreen icon={SearchX} title="No approved product matches">
          <p>Nothing matches “{q}”.</p>
        </StatusScreen>
      </div>
    );
  }
  return (
    <section aria-label="Search results" className={clsx(search.isFetching && "opacity-70")}>
      <p className="mb-2 text-sm">
        {items.length} {items.length === 1 ? "product" : "products"}
        {truncated && ", more match: type more to narrow"}
        {withStock && branch && ` · available at ${branch.name}`}
      </p>
      <ul className="space-y-2">
        {items.map((hit) => (
          <li key={hit.product_id}>
            <Link
              to="/inventory/lookup"
              search={{ q, product: hit.product_id }}
              className="glass flex min-h-14 items-center justify-between gap-3 px-4 py-3"
            >
              <span className="min-w-0">
                <span className="block font-bold text-ink">{hit.display_label}</span>
                <span className="block truncate text-xs">
                  {hit.skus.map((s) => s.stock_code).join(", ") || "No SKU yet"}
                </span>
              </span>
              {hit.available_to_promise != null && (
                <span className="shrink-0 text-right">
                  <span className="block text-lg font-extrabold text-ink">
                    {formatQty(hit.available_to_promise)}
                  </span>
                  <span className="block text-xs">available to sell</span>
                </span>
              )}
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}

function ResultCard({
  productId,
  onViewed,
}: {
  productId: string;
  onViewed: (item: RecentItem) => void;
}) {
  const product = useRecord<Product>("products", productId);
  const skus = useAllRecords<Sku>("skus", { parent_id: productId, status: "approved" });
  const [skuId, setSkuId] = useState<string | null>(null);
  const label = product.data?.display_label;

  useEffect(() => {
    if (label) onViewed({ productId, label, viewedAt: new Date().toISOString() });
    // Record the view once per product opened.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [productId, label]);

  if (product.isPending) return <Loading />;
  if (product.error) return <ErrorNotice error={product.error} />;
  const p = product.data;
  const list = skus.data ?? [];
  const sku = list.find((s) => s.id === skuId) ?? list[0] ?? null;

  return (
    <>
      <article aria-label={p.display_label} className="glass flex flex-col gap-3 px-4 py-4">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-lg font-extrabold text-ink">{p.display_label}</h2>
            <span className="chip bg-brand-50 px-2 py-0.5 text-xs text-brand-700">
              {humanize(p.kind)}
            </span>
          </div>
          {sku && (
            <p className="text-sm">
              {sku.stock_code} · {sku.presentation} · counted in {sku.base_unit}
            </p>
          )}
        </div>

        {skus.isPending ? (
          <Loading />
        ) : skus.error ? (
          <ErrorNotice error={skus.error} />
        ) : !sku ? (
          <p className="text-sm text-ink-subtle">
            No approved SKU yet: this product can&apos;t be stocked.
          </p>
        ) : (
          <>
            {list.length > 1 && (
              <div role="group" aria-label="Pack" className="flex flex-wrap gap-1.5">
                {list.map((s) => (
                  <button
                    key={s.id}
                    type="button"
                    aria-pressed={s.id === sku.id}
                    onClick={() => setSkuId(s.id)}
                    className={clsx(
                      "min-h-10 rounded-full px-3 text-sm font-semibold",
                      s.id === sku.id
                        ? "bg-brand-600 text-white"
                        : "bg-white/80 text-ink-muted ring-1 ring-line",
                    )}
                  >
                    {s.stock_code}
                  </button>
                ))}
              </div>
            )}
            <BranchStock sku={sku} />
            <dl className="divide-y divide-line text-sm">
              <Fact label="Wholesale price">
                <Wholesale skuId={sku.id} />
              </Fact>
              <Fact label="Pick first">
                <PickFirst skuId={sku.id} />
              </Fact>
              <Fact label="Shelf">
                <span className="text-ink-subtle">Arrives with shelf and bin locations</span>
              </Fact>
            </dl>
          </>
        )}
      </article>
      <Actions productId={p.id} skuId={sku?.id ?? null} />
    </>
  );
}

/**
 * The wholesale price in force at the working branch (its own branch price, else the
 * organization's, BD-44), excl. VAT; needs price access (quote, manage or approve).
 */
function Wholesale({ skuId }: { skuId: string }) {
  const access = useCatalogueAccess();
  const me = useCurrentMe();
  const here = workingBranch(me);
  // At the working branch when prices can be read there; else the organization's list.
  const readsHere =
    !!here &&
    (access.cost ||
      me.branches.some((b) => b.branch.id === here.id && b.permissions.includes("pricing.quote")));
  const prices = useSkuPrices(access.prices ? skuId : null, readsHere ? here.id : null);
  if (!access.prices) return <span className="text-ink-subtle">Not shown for your role</span>;
  if (prices.isPending) return <>…</>;
  if (prices.error) return <span className="text-danger">Couldn&apos;t load</span>;
  const w = headlineWholesale(prices.data);
  if (!w) return <span className="text-ink-subtle">No price yet</span>;
  return (
    <>
      {formatKes(w.price)}{" "}
      <span className="text-xs font-normal text-ink-subtle">/ {w.unit_code}, excl. VAT</span>
      <span className="block text-xs font-normal text-ink-subtle">
        {w.source === "branch"
          ? `${prices.data.branch?.name ?? "Branch"} price`
          : "organization price"}
      </span>
    </>
  );
}

function Fact({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-start justify-between gap-3 py-2">
      <dt className="shrink-0 text-ink-muted">{label}</dt>
      <dd className="min-w-0 text-right font-semibold text-ink">{children}</dd>
    </div>
  );
}

const STATUS_TILE = {
  in_stock: { tile: "bg-brand-50/70", note: "" },
  below_reorder: { tile: "bg-warning-50", note: "low" },
  out_of_stock: { tile: "bg-danger-50", note: "out" },
} as const;

function BranchStock({ sku }: { sku: Sku }) {
  const me = useCurrentMe();
  const access = batchAccess(me);
  const stock = useSkuStock(sku.id, access.stock);
  if (!access.stock)
    return <p className="text-sm text-ink-subtle">Stock figures need stock access.</p>;
  if (stock.isPending) return <Loading label="Loading stock…" />;
  if (stock.error) return <ErrorNotice error={stock.error} />;
  return (
    <ul aria-label="Stock by branch" className="grid grid-cols-2 gap-2">
      {stock.data.branches.map((b) => {
        const s = STATUS_TILE[b.status];
        return (
          <li key={b.branch_id} className={clsx("min-w-0 rounded-control px-3 py-2.5", s.tile)}>
            <span className="block truncate text-xs font-semibold text-ink-muted">
              {b.branch_name}
              {s.note && ` · ${s.note}`}
            </span>
            <span className="block text-xl font-extrabold text-ink">
              {formatQty(b.quantities.available_to_promise)}
            </span>
            <span className="block text-xs">
              available to sell
              {b.quantities.reserved > 0 && ` · ${formatQty(b.quantities.reserved)} reserved`}
              {b.quantities.on_hand !== b.quantities.usable &&
                ` · ${formatQty(b.quantities.on_hand)} on hand`}
            </span>
          </li>
        );
      })}
    </ul>
  );
}

function PickFirst({ skuId }: { skuId: string }) {
  const me = useCurrentMe();
  const access = batchAccess(me);
  const batches = useSkuBatches(skuId, access.batches);
  if (!access.batches) return <span className="text-ink-subtle">Needs batch access</span>;
  if (batches.isPending) return <span className="text-ink-subtle">Loading…</span>;
  if (batches.error) return <span className="text-danger">Couldn&apos;t load batches</span>;
  const first = pickFirst(batches.data.items);
  if (!first) return <span className="text-ink-subtle">No sellable batch</span>;
  return (
    <>
      {first.lot_number} · exp {formatExpiry(first.expires_on, first.expiry_precision)}
      <span className="block text-xs font-normal text-ink-subtle">
        {first.branch_name} · {first.location_code} · earliest expiry, not enforced
      </span>
    </>
  );
}

function Actions({ productId, skuId }: { productId: string; skuId: string | null }) {
  const me = useCurrentMe();
  const canAdjust = branchesWith(me, ["inventory.adjust.post"]).length > 0;
  const canRequest = branchesWith(me, ["transfers.request"]).some((b) => b.kind === "branch");
  const canCount =
    branchesWith(me, ["inventory.count.post"]).length > 0 ||
    branchesWith(me, ["inventory.count.approve"]).length > 0;
  const tile =
    "flex min-h-12 flex-col items-center justify-center rounded-control border border-line bg-white/80 px-2 py-2 text-center text-sm font-bold";
  return (
    <section aria-label="Actions" className="grid grid-cols-3 gap-2">
      {canAdjust ? (
        <AdjustLink productId={productId} className={clsx(tile, "text-ink hover:bg-brand-50")}>
          Adjust
        </AdjustLink>
      ) : (
        <button type="button" disabled className={clsx(tile, "text-ink-subtle")}>
          Adjust
          <span className="text-[0.65rem] font-medium">Not in your roles</span>
        </button>
      )}
      {canCount ? (
        <Link
          to="/inventory/stock-take/new"
          search={{ product: productId }}
          className={clsx(tile, "text-ink hover:bg-brand-50")}
        >
          Count
        </Link>
      ) : (
        <button type="button" disabled className={clsx(tile, "text-ink-subtle")}>
          Count
          <span className="text-[0.65rem] font-medium">Not in your roles</span>
        </button>
      )}
      {canRequest && skuId ? (
        <Link
          to="/inventory/transfers/new"
          search={{ sku: skuId }}
          className={clsx(tile, "text-ink hover:bg-brand-50")}
        >
          Transfer
        </Link>
      ) : (
        <button type="button" disabled className={clsx(tile, "text-ink-subtle")}>
          Transfer
          <span className="text-[0.65rem] font-medium">Not in your roles</span>
        </button>
      )}
    </section>
  );
}

const TIME = new Intl.DateTimeFormat("en-KE", { timeStyle: "short" });

function Recent({ items, q, onClear }: { items: RecentItem[]; q: string; onClear: () => void }) {
  if (items.length === 0) return null;
  return (
    <section aria-labelledby="recent-heading" className="mt-2">
      <div className="flex items-center justify-between">
        <h2 id="recent-heading" className="text-base font-extrabold text-ink">
          Recently viewed
        </h2>
        <button type="button" onClick={onClear} className="btn btn-ghost min-h-10 px-3 text-sm">
          Clear
        </button>
      </div>
      <ul className="mt-2 space-y-2">
        {items.map((r) => (
          <li key={r.productId}>
            <Link
              to="/inventory/lookup"
              search={{ q: q || undefined, product: r.productId }}
              className="glass flex min-h-12 items-center justify-between gap-3 px-4 py-2.5"
            >
              <span className="min-w-0 truncate font-bold text-ink">{r.label}</span>
              <span className="shrink-0 text-xs">{TIME.format(new Date(r.viewedAt))}</span>
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}
