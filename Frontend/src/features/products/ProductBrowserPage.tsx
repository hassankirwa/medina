//! Product browser (Appendix A.5): approved products for everyone with catalogue
//! access. Typing searches by name, generic, brand or ATC code; with stock access
//! each SKU shows what is available at the working branch.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { PackageSearch, Search, SearchX } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { workingBranch } from "../me/access";
import {
  searchable,
  useCatalogueList,
  useProductSearch,
  type Product,
  type SearchHit,
} from "./api";
import { formatQty, humanize } from "./labels";
import { Loading, ProductsShell, StatusBadge } from "./ProductsShell";
import { useCatalogueAccess } from "./access";

const TIER_LABEL: Record<SearchHit["tier"], string> = {
  atc_code: "ATC group",
  exact: "Exact match",
  prefix: "Starts with",
  words: "All words",
};

const MATCHED_LABEL: Record<SearchHit["matched_on"], string> = {
  atc_code: "ATC code",
  name: "name",
  source_label: "source wording",
  brand: "brand",
  generic: "generic name",
  words: "words",
};

export function ProductBrowserPage({ q = "" }: { q?: string }) {
  const navigate = useNavigate();
  const [text, setText] = useState(q);
  const input = useRef<HTMLInputElement>(null);

  // Keep the URL in step with what's typed, so a search can be shared or reloaded.
  useEffect(() => {
    const t = setTimeout(() => {
      if (text !== q)
        void navigate({ to: "/products", search: { q: text || undefined }, replace: true });
    }, 250);
    return () => clearTimeout(t);
  }, [text, q, navigate]);

  return (
    <ProductsShell tab="browse">
      <div className="text-center">
        <h1 className="text-3xl font-extrabold tracking-tight sm:text-4xl">Products</h1>
        <p className="mt-2 text-lg">Find a medicine or item by name, generic, brand or ATC code.</p>
      </div>
      <form
        role="search"
        className="mx-auto mt-6 max-w-3xl"
        onSubmit={(e) => {
          e.preventDefault();
          void navigate({ to: "/products", search: { q: text || undefined }, replace: true });
        }}
      >
        <label className="glass flex min-h-14 items-center gap-3 rounded-2xl px-4 focus-within:ring-2 focus-within:ring-brand-400">
          <Search aria-hidden className="size-6 shrink-0 text-ink" />
          <input
            ref={input}
            type="search"
            autoFocus
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setText("")}
            placeholder="Amoxicillin, Synthamox, J01…"
            aria-label="Search products"
            className="min-w-0 flex-1 bg-transparent text-lg text-ink outline-none placeholder:text-ink-subtle"
          />
        </label>
      </form>
      <div className="mx-auto mt-6 max-w-5xl">
        {searchable(q) ? <SearchResults q={q} /> : <ApprovedList hint={q.trim() !== ""} />}
      </div>
    </ProductsShell>
  );
}

function SearchResults({ q }: { q: string }) {
  const me = useCurrentMe();
  const access = useCatalogueAccess();
  const branch = workingBranch(me);
  const withStock = access.stock && branch != null;
  const search = useProductSearch(q, withStock ? branch.id : null);

  if (search.isPending) return <Loading label="Searching…" />;
  if (search.error) return <ErrorNotice error={search.error} />;
  const { items, truncated } = search.data;
  if (items.length === 0) {
    return (
      <div className="glass mx-auto max-w-md px-6 py-8">
        <StatusScreen icon={SearchX} title="No approved product matches">
          <p>
            Nothing matches “{q}”. Search finds whole words and word beginnings, not spelling
            variants.
          </p>
        </StatusScreen>
      </div>
    );
  }
  return (
    <section aria-label="Search results" className={clsx(search.isFetching && "opacity-70")}>
      <p className="mb-3 text-sm">
        {items.length} {items.length === 1 ? "product" : "products"}
        {truncated && ", more match: type more to narrow"}
        {withStock ? (
          <>
            {" "}
            · stock at <span className="font-semibold text-ink">{branch.name}</span>
          </>
        ) : access.stock ? (
          " · choose a working branch to see stock"
        ) : null}
      </p>
      <ul className="space-y-3">
        {items.map((hit) => (
          <li key={hit.product_id}>
            <HitCard hit={hit} withStock={withStock} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function HitCard({ hit, withStock }: { hit: SearchHit; withStock: boolean }) {
  return (
    <Link
      to="/products/p/$productId"
      params={{ productId: hit.product_id }}
      className="glass block px-4 py-4 transition hover:ring-2 hover:ring-brand-300 sm:px-6"
    >
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="min-w-0">
          <h2 className="text-lg font-bold text-ink">{hit.display_label}</h2>
          <p className="mt-0.5 text-sm">
            {[
              hit.generic_names.join(" + "),
              hit.dosage_form && humanize(hit.dosage_form),
              hit.route && humanize(hit.route),
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
          <div className="mt-2 flex flex-wrap gap-1.5">
            <span className="chip bg-brand-50 px-2.5 py-0.5 text-xs text-brand-700">
              {TIER_LABEL[hit.tier]}: {MATCHED_LABEL[hit.matched_on]}
            </span>
            {hit.atc_code && (
              <span className="chip bg-white px-2.5 py-0.5 text-xs text-ink-muted ring-1 ring-line">
                ATC {hit.atc_code}
              </span>
            )}
            {hit.manufacturer_name && (
              <span className="chip bg-white px-2.5 py-0.5 text-xs text-ink-muted ring-1 ring-line">
                {hit.manufacturer_name}
                {!hit.manufacturer_verified && " (unverified)"}
              </span>
            )}
          </div>
        </div>
        {withStock && hit.available != null && (
          <div className="shrink-0 text-left sm:text-right">
            <p
              className={clsx(
                "text-2xl font-extrabold",
                hit.available > 0 ? "text-success" : "text-ink-subtle",
              )}
            >
              {formatQty(hit.available)}
            </p>
            <p className="text-xs">available (base units)</p>
          </div>
        )}
      </div>
      {hit.skus.length > 0 ? (
        <ul className="mt-3 divide-y divide-line rounded-control border border-line bg-white/70">
          {hit.skus.map((s) => (
            <li key={s.id} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
              <span className="min-w-0">
                <span className="font-semibold text-ink">{s.display_label}</span>
                <span className="ml-2 text-xs text-ink-subtle">{s.stock_code}</span>
              </span>
              {s.stock && (
                <span className="text-sm">
                  <span className="font-bold text-ink">{formatQty(s.stock.available)}</span>{" "}
                  available · {formatQty(s.stock.on_hand)} on hand ({s.base_unit})
                </span>
              )}
            </li>
          ))}
        </ul>
      ) : (
        <p className="mt-3 text-sm text-ink-subtle">
          No approved SKU yet: it can't be stocked or sold.
        </p>
      )}
    </Link>
  );
}

/** With nothing typed: approved products, oldest first, a page at a time. */
function ApprovedList({ hint }: { hint: boolean }) {
  const [pages, setPages] = useState<Array<string | undefined>>([undefined]);
  return (
    <section aria-label="Approved products">
      {hint && (
        <p className="mb-3 text-center text-sm">Type at least two letters or digits to search.</p>
      )}
      <ul className="grid gap-3 sm:grid-cols-2">
        {pages.map((after, i) => (
          <ApprovedPage
            key={after ?? "first"}
            after={after}
            last={i === pages.length - 1}
            onMore={(next) => setPages((p) => [...p, next])}
          />
        ))}
      </ul>
    </section>
  );
}

function ApprovedPage({
  after,
  last,
  onMore,
}: {
  after?: string;
  last: boolean;
  onMore: (next: string) => void;
}) {
  const page = useCatalogueList("products", { status: "approved", after, limit: 24 });
  if (page.isPending)
    return (
      <li className="sm:col-span-2">
        <Loading />
      </li>
    );
  if (page.error)
    return (
      <li className="sm:col-span-2">
        <ErrorNotice error={page.error} />
      </li>
    );
  const items = page.data.items as Product[];
  if (!after && items.length === 0) {
    return (
      <li className="sm:col-span-2">
        <div className="glass mx-auto max-w-md px-6 py-8">
          <StatusScreen icon={PackageSearch} title="No approved products yet">
            <p>Products appear here once a second steward approves them.</p>
          </StatusScreen>
        </div>
      </li>
    );
  }
  return (
    <>
      {items.map((p) => (
        <li key={p.id}>
          <Link
            to="/products/p/$productId"
            params={{ productId: p.id }}
            className="glass flex h-full items-start justify-between gap-3 px-4 py-4 transition hover:ring-2 hover:ring-brand-300"
          >
            <span className="min-w-0">
              <span className="block font-bold text-ink">{p.display_label}</span>
              <span className="block text-sm">
                {humanize(p.kind)}
                {p.atc_code && ` · ATC ${p.atc_code}`}
              </span>
            </span>
            <StatusBadge status={p.status} />
          </Link>
        </li>
      ))}
      {last && page.data.next_cursor && (
        <li className="flex justify-center sm:col-span-2">
          <button
            type="button"
            className="btn btn-outline"
            onClick={() => onMore(page.data.next_cursor as string)}
          >
            Show more
          </button>
        </li>
      )}
    </>
  );
}
