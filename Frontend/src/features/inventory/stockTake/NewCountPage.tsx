//! Start a stock count (/inventory/stock-take/new?site=&product=): the branch, what to count
//! (the whole branch, or chosen locations, products and categories), whether to freeze that
//! stock while it is counted (on by default), and a note. Opened from a product, it starts
//! with that product chosen.

import { useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Plus, Search, Snowflake, X } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { useLocations } from "../../procurement/api";
import { searchable, useProductSearch, useRecord, type Product } from "../../products/api";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { useProductCategories } from "../../products/stockApi";
import { pickBranch } from "../../products/stockAdjust";
import { InventoryShell } from "../InventoryShell";
import { useStartCount } from "./api";
import { COUNT_ERROR, startSites } from "./labels";

export interface NewCountSearch {
  site?: string;
  product?: string;
}

const CRUMBS = [{ label: "Stock take", to: "/inventory/stock-take" }, { label: "Start count" }];

interface Chosen {
  id: string;
  label: string;
}

export function NewCountPage({ site, product }: NewCountSearch) {
  const me = useCurrentMe();
  const sites = startSites(me);
  const start = useRecord<Product>("products", product);
  if (sites.length === 0) {
    return (
      <InventoryShell tab="stocktake" crumbs={CRUMBS}>
        <NoAccess what="stock counts" />
      </InventoryShell>
    );
  }
  return (
    <InventoryShell tab="stocktake" crumbs={CRUMBS}>
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Start a stock count
          </h1>
          <p className="mt-1">
            Choose what to count. The count sheet lists every batch in stock there; counters then
            count each line on a phone or computer.
          </p>
        </header>
        {product && start.isPending ? (
          <Loading />
        ) : (
          <StartForm
            sites={sites}
            initialSite={pickBranch(sites, site ?? me.working_branch_id ?? undefined)}
            initialProducts={
              start.data ? [{ id: start.data.id, label: start.data.display_label }] : []
            }
          />
        )}
      </div>
    </InventoryShell>
  );
}

function StartForm({
  sites,
  initialSite,
  initialProducts,
}: {
  sites: Array<{ id: string; name: string }>;
  initialSite: string | null;
  initialProducts: Chosen[];
}) {
  const navigate = useNavigate();
  const startCount = useStartCount();
  const key = useIdempotencyKey();
  const [siteId, setSiteId] = useState(initialSite);
  const [whole, setWhole] = useState(initialProducts.length === 0);
  const [locationIds, setLocationIds] = useState<string[]>([]);
  const [products, setProducts] = useState<Chosen[]>(initialProducts);
  const [categoryIds, setCategoryIds] = useState<string[]>([]);
  const [freeze, setFreeze] = useState(true);
  const [note, setNote] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const locations = useLocations(siteId);
  const categories = useProductCategories();
  const countable = (locations.data ?? []).filter((l) => l.active && l.location_type !== "transit");
  const site = sites.find((s) => s.id === siteId);

  const toggle = (list: string[], v: string) =>
    list.includes(v) ? list.filter((x) => x !== v) : [...list, v];

  const submit = () => {
    if (!siteId) return setProblem("Choose the branch to count.");
    if (!whole && locationIds.length + products.length + categoryIds.length === 0)
      return setProblem(
        "Choose at least one location, product or category, or count the whole branch.",
      );
    setProblem(null);
    startCount.mutate(
      {
        key: key.key(),
        body: {
          site_id: siteId,
          location_ids: whole ? [] : locationIds,
          product_ids: whole ? [] : products.map((p) => p.id),
          category_ids: whole ? [] : categoryIds,
          sku_ids: [],
          freeze,
          note: note.trim() || null,
        },
      },
      {
        onSuccess: (c) =>
          void navigate({ to: "/inventory/stock-take/$countId", params: { countId: c.id } }),
        onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
      },
    );
  };

  return (
    <>
      <section aria-label="Branch" className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
        {sites.length > 1 ? (
          <SelectField
            label="Branch"
            className="sm:max-w-xs"
            value={siteId ?? ""}
            options={sites.map((s) => ({ value: s.id, label: s.name }))}
            onChange={(v) => {
              setSiteId(v);
              setLocationIds([]);
            }}
          />
        ) : (
          <div>
            <p className="text-xs font-semibold text-ink-subtle">Branch</p>
            <p className="font-bold">{site?.name}</p>
          </div>
        )}
      </section>

      <section
        aria-labelledby="scope-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="scope-heading" className="text-xl font-bold">
          What to count
        </h2>
        <fieldset className="flex flex-col gap-2 sm:flex-row sm:gap-6">
          <legend className="sr-only">Scope</legend>
          <label className="flex min-h-11 cursor-pointer items-center gap-3 font-semibold">
            <input
              type="radio"
              name="scope"
              className="size-5 accent-brand-600"
              checked={whole}
              onChange={() => setWhole(true)}
            />
            The whole branch
          </label>
          <label className="flex min-h-11 cursor-pointer items-center gap-3 font-semibold">
            <input
              type="radio"
              name="scope"
              className="size-5 accent-brand-600"
              checked={!whole}
              onChange={() => setWhole(false)}
            />
            Part of the branch
          </label>
        </fieldset>
        {whole ? (
          <p className="text-sm">
            Every location at {site?.name ?? "the branch"} except stock in transit, and every
            product in stock there.
          </p>
        ) : (
          <div className="flex flex-col gap-5">
            <p className="text-sm">
              Count only what you choose. Pick locations, products or categories, or a mix: with
              locations and products both chosen, only those products in those locations.
            </p>
            <fieldset className="flex flex-col gap-2">
              <legend className="mb-1 text-sm font-semibold text-ink">Locations</legend>
              {locations.isPending ? (
                <Loading />
              ) : locations.error ? (
                <ErrorNotice error={locations.error} />
              ) : (
                <ul className="grid gap-1 sm:grid-cols-2">
                  {countable.map((l) => (
                    <li key={l.id}>
                      <label className="flex min-h-11 cursor-pointer items-center gap-3">
                        <input
                          type="checkbox"
                          className="size-5 accent-brand-600"
                          checked={locationIds.includes(l.id)}
                          onChange={() => setLocationIds((x) => toggle(x, l.id))}
                        />
                        <span>
                          <span className="font-semibold">{l.code}</span> · {l.name}
                        </span>
                      </label>
                    </li>
                  ))}
                </ul>
              )}
              <p className="text-xs text-ink-subtle">None ticked: every location.</p>
            </fieldset>

            <ProductPicker
              siteId={siteId}
              chosen={products}
              onAdd={(p) => setProducts((x) => [...x, p])}
              onRemove={(id) => setProducts((x) => x.filter((p) => p.id !== id))}
            />

            <fieldset className="flex flex-col gap-2">
              <legend className="mb-1 text-sm font-semibold text-ink">Categories</legend>
              {categories.isPending ? (
                <Loading />
              ) : categories.error ? (
                <ErrorNotice error={categories.error} />
              ) : (
                <ul className="grid gap-1 sm:grid-cols-2">
                  {categories.data.map((c) => (
                    <li key={c.id}>
                      <label className="flex min-h-11 cursor-pointer items-center gap-3">
                        <input
                          type="checkbox"
                          className="size-5 accent-brand-600"
                          checked={categoryIds.includes(c.id)}
                          onChange={() => setCategoryIds((x) => toggle(x, c.id))}
                        />
                        {c.name}
                      </label>
                    </li>
                  ))}
                </ul>
              )}
            </fieldset>
          </div>
        )}
      </section>

      <section
        aria-labelledby="freeze-heading"
        className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
      >
        <h2 id="freeze-heading" className="flex items-center gap-2 text-xl font-bold">
          <Snowflake aria-hidden className="size-5 text-brand-600" /> Freeze while counting
        </h2>
        <label className="flex min-h-11 cursor-pointer items-center gap-3 font-semibold text-ink">
          <input
            type="checkbox"
            className="size-5 accent-brand-600"
            checked={freeze}
            onChange={(e) => setFreeze(e.target.checked)}
          />
          Freeze this stock until the count is approved or cancelled
        </label>
        <p className={clsx("text-sm", !freeze && "text-warning")}>
          {freeze
            ? "Nothing can move the stock being counted: picking for orders, goods received, transfers and adjustments for these products and locations wait. Customers can still order and reserve it. A reviewer can lift the freeze early."
            : "Stock keeps moving while you count. The count still works, but a busy shelf is harder to count right."}
        </p>
      </section>

      <section aria-label="Note" className="glass px-5 py-5 sm:px-7">
        <Field label="Note for the counters (optional)">
          {(p) => (
            <textarea
              {...p}
              maxLength={1000}
              className={`${inputClass} min-h-20 py-2`}
              value={note}
              onChange={(e) => setNote(e.target.value)}
            />
          )}
        </Field>
      </section>

      {problem && (
        <p role="alert" className="rounded-control bg-danger-50 px-3 py-2 text-sm text-danger">
          {problem}
        </p>
      )}
      <ErrorNotice error={startCount.error} friendly={COUNT_ERROR} />
      <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
        <button
          type="button"
          className="btn btn-outline"
          onClick={() => void navigate({ to: "/inventory/stock-take" })}
        >
          Cancel
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={startCount.isPending}
          onClick={submit}
        >
          {startCount.isPending && <Spinner className="size-5" />}
          Start count
        </button>
      </div>
    </>
  );
}

function ProductPicker({
  siteId,
  chosen,
  onAdd,
  onRemove,
}: {
  siteId: string | null;
  chosen: Chosen[];
  onAdd: (p: Chosen) => void;
  onRemove: (id: string) => void;
}) {
  const [q, setQ] = useState("");
  const results = useProductSearch(q, siteId);
  const hits = searchable(q) ? (results.data?.items ?? []) : [];
  return (
    <div className="flex flex-col gap-2">
      <label htmlFor="count-product" className="text-sm font-semibold text-ink">
        Products
      </label>
      {chosen.length > 0 && (
        <ul aria-label="Chosen products" className="flex flex-wrap gap-2">
          {chosen.map((p) => (
            <li key={p.id}>
              <span className="chip min-h-11 bg-brand-50 py-1 pr-1 text-brand-700">
                <span className="break-words">{p.label}</span>
                <button
                  type="button"
                  aria-label={`Remove ${p.label}`}
                  onClick={() => onRemove(p.id)}
                  className="grid size-9 shrink-0 place-items-center rounded-full hover:bg-brand-100"
                >
                  <X aria-hidden className="size-4" />
                </button>
              </span>
            </li>
          ))}
        </ul>
      )}
      <span className="relative">
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
        />
        <input
          id="count-product"
          type="search"
          className={`${inputClass} pl-9`}
          placeholder="Name or stock code"
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
      </span>
      {searchable(q) &&
        (results.isPending ? (
          <Loading label="Searching…" />
        ) : results.error ? (
          <ErrorNotice error={results.error} />
        ) : hits.length === 0 ? (
          <p className="text-sm">No approved product matches.</p>
        ) : (
          <ul aria-label="Matching products" className="divide-y divide-line">
            {hits.slice(0, 8).map((h) => {
              const taken = chosen.some((c) => c.id === h.product_id);
              return (
                <li
                  key={h.product_id}
                  className="flex min-h-11 items-center justify-between gap-3 py-2"
                >
                  <span className="min-w-0 break-words">
                    <span className="font-semibold">{h.display_label}</span>{" "}
                    <span className="text-xs text-ink-subtle">
                      {h.skus.map((s) => s.stock_code).join(", ")}
                    </span>
                  </span>
                  <button
                    type="button"
                    className="btn btn-outline shrink-0"
                    disabled={taken}
                    aria-label={`Add ${h.display_label}`}
                    onClick={() => {
                      onAdd({ id: h.product_id, label: h.display_label });
                      setQ("");
                    }}
                  >
                    <Plus aria-hidden className="size-4" />
                    {taken ? "Added" : "Add"}
                  </button>
                </li>
              );
            })}
          </ul>
        ))}
    </div>
  );
}
