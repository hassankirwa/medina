//! Stock on hand (/inventory/stock?status=&branch=&category=&q=): every approved product
//! with its stock over the user's branches (or one): on hand, sellable, reserved, available
//! to sell, off sale (quarantine, damaged, expired), nearest expiry and the stock status.
//! A table with a sticky header and first column on wide screens, cards on a phone.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronLeft, ChevronRight, PackageSearch, Search } from "lucide-react";
import { useEffect, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { batchAccess } from "../products/batchesApi";
import { formatQty } from "../products/labels";
import { Loading } from "../products/ProductsShell";
import {
  useProductCategories,
  useProductList,
  type ProductListItem,
  type ProductStockStatus,
} from "../products/stockApi";
import {
  EXPIRY_TEXT_TONE,
  PRODUCT_STOCK_LABEL,
  PRODUCT_STOCK_TONE,
  STOCK_FILTERS,
  daysUntil,
  expiryBand,
  formatDate,
} from "../products/stockLabels";
import { InventoryShell } from "./InventoryShell";
import { isStockStatus, offSale, type StockSearch } from "./inventory";

const PAGE = 50;

export function StockPage(search: StockSearch) {
  return (
    <InventoryShell tab="stock" crumbs={[{ label: "Stock on hand" }]}>
      <Stock {...search} />
    </InventoryShell>
  );
}

function Stock(search: StockSearch) {
  const me = useCurrentMe();
  const { stockBranches } = batchAccess(me);
  const navigate = useNavigate();
  const categories = useProductCategories();
  const go = (next: Partial<StockSearch>) =>
    void navigate({ to: "/inventory/stock", search: { ...search, ...next }, replace: true });

  // The search box follows the URL, written back after a short pause.
  const [text, setText] = useState(search.q ?? "");
  useEffect(() => {
    const t = setTimeout(() => {
      const q = text.trim() || undefined;
      if (q !== search.q) go({ q });
    }, 300);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only the typed text restarts the pause
  }, [text]);

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-1">
        <h1 className="text-3xl font-extrabold tracking-tight">Stock on hand</h1>
        <p>
          What every product holds{" "}
          {search.branch
            ? `at ${stockBranches.find((b) => b.id === search.branch)?.name ?? "this branch"}`
            : "across your branches"}
          , in each pack&apos;s base unit.
        </p>
      </div>

      <div className="glass flex flex-col gap-3 px-4 py-4 sm:px-5 lg:flex-row lg:items-end">
        <label className="flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink-muted lg:flex-[2_1_16rem]">
          Search
          <span className="relative">
            <Search
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
            />
            <input
              type="search"
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder="Name, generic name or SKU-000123"
              className="min-h-11 w-full rounded-control border border-line bg-white pr-3 pl-9 font-medium text-ink"
            />
          </span>
        </label>
        <Select
          label="Status"
          value={search.status ?? ""}
          onChange={(v) => go({ status: isStockStatus(v) ? v : undefined })}
          options={[
            { value: "", label: "Any status" },
            ...STOCK_FILTERS.map((s) => ({ value: s, label: PRODUCT_STOCK_LABEL[s] })),
          ]}
        />
        {stockBranches.length > 1 && (
          <Select
            label="Branch"
            value={search.branch ?? ""}
            onChange={(v) => go({ branch: v || undefined })}
            options={[
              { value: "", label: "All my branches" },
              ...stockBranches.map((b) => ({ value: b.id, label: b.name })),
            ]}
          />
        )}
        <Select
          label="Category"
          value={search.category ?? ""}
          onChange={(v) => go({ category: v || undefined })}
          options={[
            { value: "", label: "All categories" },
            ...(categories.data ?? []).map((c) => ({ value: c.id, label: c.name })),
          ]}
        />
      </div>

      <Results key={JSON.stringify(search)} search={search} />
    </div>
  );
}

function Select({
  label,
  value,
  onChange,
  options,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  options: Array<{ value: string; label: string }>;
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink-muted lg:flex-[1_1_11rem]">
      {label}
      <select
        className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink"
        value={value}
        onChange={(e) => onChange(e.target.value)}
      >
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
    </label>
  );
}

/** One page of results; the cursors of earlier pages stay in memory for "Previous". */
function Results({ search }: { search: StockSearch }) {
  const [cursors, setCursors] = useState<Array<string | undefined>>([undefined]);
  const after = cursors[cursors.length - 1];
  const list = useProductList({
    status: "approved",
    q: search.q,
    category_id: search.category,
    stock_status: search.status,
    branch_id: search.branch,
    limit: PAGE,
    after,
  });

  if (list.isPending) return <Loading />;
  if (list.error) return <ErrorNotice error={list.error} />;
  const { items, total, next_cursor } = list.data;
  if (items.length === 0) {
    return (
      <div className="glass px-6 py-8">
        <StatusScreen icon={PackageSearch} title="No products match">
          <p>Try another status, branch or search.</p>
        </StatusScreen>
      </div>
    );
  }
  const first = (cursors.length - 1) * PAGE + 1;
  return (
    <section aria-label="Stock on hand" className="flex flex-col gap-3">
      <StockTable items={items} />
      <StockCards items={items} />
      <div className="flex flex-wrap items-center justify-between gap-3 text-sm">
        <span>
          {formatQty(first)}–{formatQty(first + items.length - 1)} of {formatQty(total)} products
        </span>
        <span className="flex gap-2">
          <button
            type="button"
            className="btn btn-outline"
            disabled={cursors.length === 1 || list.isFetching}
            onClick={() => setCursors((c) => c.slice(0, -1))}
          >
            <ChevronLeft aria-hidden className="size-4" /> Previous
          </button>
          <button
            type="button"
            className="btn btn-outline"
            disabled={!next_cursor || list.isFetching}
            onClick={() => next_cursor && setCursors((c) => [...c, next_cursor])}
          >
            Next <ChevronRight aria-hidden className="size-4" />
          </button>
        </span>
      </div>
    </section>
  );
}

function StatusChip({ status }: { status: ProductStockStatus | null | undefined }) {
  if (!status) return <span className="text-ink-subtle">—</span>;
  return (
    <span
      className={clsx("chip px-2.5 py-0.5 text-xs whitespace-nowrap", PRODUCT_STOCK_TONE[status])}
    >
      {PRODUCT_STOCK_LABEL[status]}
    </span>
  );
}

function Expiry({ date }: { date: string | null | undefined }) {
  if (!date) return <span className="text-ink-subtle">—</span>;
  return <span className={EXPIRY_TEXT_TONE[expiryBand(daysUntil(date))]}>{formatDate(date)}</span>;
}

const qty = (n: number | null | undefined) => (n == null ? "—" : formatQty(n));

function StockTable({ items }: { items: ProductListItem[] }) {
  const th = "border-b border-line px-3 py-3 whitespace-nowrap";
  return (
    <div className="relative hidden max-h-[70vh] overflow-auto rounded-lg border border-line bg-white md:block">
      <table className="w-full min-w-[76rem] border-separate border-spacing-0 text-sm">
        <caption className="sr-only">Stock on hand by product</caption>
        <thead className="sticky top-0 z-10 bg-brand-50 text-xs font-semibold text-ink-muted">
          <tr>
            <th className={clsx(th, "sticky left-0 z-20 bg-brand-50 text-left")}>Product</th>
            <th className={clsx(th, "text-left")}>Brand name</th>
            <th className={clsx(th, "text-left")}>Generic name</th>
            <th className={clsx(th, "text-left")}>Category</th>
            <th className={clsx(th, "text-right")}>On hand</th>
            <th className={clsx(th, "text-right")}>Sellable</th>
            <th className={clsx(th, "text-right")}>Reserved</th>
            <th className={clsx(th, "text-right")}>Available to sell</th>
            <th className={clsx(th, "text-right")}>Off sale</th>
            <th className={clsx(th, "text-left")}>Nearest expiry</th>
            <th className={clsx(th, "text-left")}>Status</th>
          </tr>
        </thead>
        <tbody>
          {items.map((p) => {
            const units = [...new Set(p.skus.map((s) => s.base_unit))].join(" / ");
            const td = "border-b border-line/70 px-3 py-2.5 whitespace-nowrap";
            return (
              <tr key={p.id} className="group hover:bg-brand-50/40">
                <td
                  className={clsx(
                    td,
                    "sticky left-0 max-w-[22rem] bg-white whitespace-normal group-hover:bg-brand-50",
                  )}
                >
                  <Link
                    to="/inventory/p/$productId"
                    params={{ productId: p.id }}
                    className="font-semibold text-ink hover:text-brand-700"
                  >
                    {p.display_label}
                  </Link>
                  <span className="block text-xs text-ink-subtle">
                    {p.skus.map((s) => s.stock_code).join(", ") || "No approved SKU"}
                    {units && ` · in ${units}`}
                  </span>
                </td>
                <td className={clsx(td, "font-semibold text-ink")}>{p.brand_name ?? "—"}</td>
                <td className={clsx(td, "min-w-40 whitespace-normal")}>
                  {p.generic_names.join(" + ") || "—"}
                </td>
                <td className={td}>{p.category?.name ?? "—"}</td>
                <td className={clsx(td, "text-right")}>{qty(p.on_hand)}</td>
                <td className={clsx(td, "text-right")}>{qty(p.usable)}</td>
                <td className={clsx(td, "text-right")}>{qty(p.reserved)}</td>
                <td className={clsx(td, "text-right font-bold text-ink")}>
                  {qty(p.available_to_promise)}
                </td>
                <td className={clsx(td, "text-right", (offSale(p) ?? 0) > 0 && "text-warning")}>
                  {qty(offSale(p))}
                </td>
                <td className={td}>
                  <Expiry date={p.nearest_expiry} />
                </td>
                <td className={td}>
                  <StatusChip status={p.stock_status} />
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function StockCards({ items }: { items: ProductListItem[] }) {
  return (
    <ul className="flex flex-col gap-2 md:hidden">
      {items.map((p) => (
        <li key={p.id}>
          <Link
            to="/inventory/p/$productId"
            params={{ productId: p.id }}
            className="glass flex flex-col gap-2 px-4 py-3"
          >
            <span className="flex items-start justify-between gap-2">
              <span className="min-w-0 font-semibold break-words text-ink">{p.display_label}</span>
              <StatusChip status={p.stock_status} />
            </span>
            <span className="grid grid-cols-3 gap-2 text-sm">
              <Mini label="To sell" value={qty(p.available_to_promise)} strong />
              <Mini label="On hand" value={qty(p.on_hand)} />
              <Mini label="Off sale" value={qty(offSale(p))} />
            </span>
            {p.nearest_expiry && (
              <span className="text-xs">
                Nearest expiry <Expiry date={p.nearest_expiry} />
              </span>
            )}
          </Link>
        </li>
      ))}
    </ul>
  );
}

function Mini({ label, value, strong }: { label: string; value: string; strong?: boolean }) {
  return (
    <span className="flex flex-col">
      <span className="text-xs text-ink-subtle">{label}</span>
      <span className={clsx("font-bold", strong ? "text-brand-700" : "text-ink")}>{value}</span>
    </span>
  );
}
