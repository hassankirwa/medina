//! One product's stock (Inventory → product): headline figures over the user's branches,
//! stock by branch with reorder rules, every batch in pick (FEFO) order and the stock
//! movements. Full width: batches and movements sit side by side on wide screens.

import { useQueries } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Package, SlidersHorizontal, Truck } from "lucide-react";
import type { ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCatalogueAccess } from "../products/access";
import { useAllRecords, useRecord, type Product, type Sku } from "../products/api";
import { formatQty } from "../products/labels";
import { Loading } from "../products/ProductsShell";
import { skuStockQuery, useStockBatches } from "../products/stockApi";
import {
  EXPIRY_TEXT_TONE,
  PRODUCT_STOCK_LABEL,
  PRODUCT_STOCK_TONE,
  expiryBand,
  formatDate,
  productStockStatus,
} from "../products/stockLabels";
import { InventoryShell } from "./InventoryShell";
import { Batches, Movements, StockByBranch } from "./productStock";

export function ProductStockPage({ productId }: { productId: string }) {
  const product = useRecord<Product>("products", productId);
  const crumbs = [
    { label: "Stock on hand", to: "/inventory/stock" },
    { label: product.data?.display_label ?? "Product" },
  ];
  return (
    <InventoryShell tab="stock" crumbs={crumbs}>
      {product.isPending ? (
        <Loading />
      ) : product.error ? (
        <ErrorNotice error={product.error} className="mx-auto max-w-xl" />
      ) : (
        <Detail product={product.data} />
      )}
    </InventoryShell>
  );
}

function Detail({ product: p }: { product: Product }) {
  const access = useCatalogueAccess();
  const skus = useAllRecords<Sku>("skus", { parent_id: p.id });
  const approved = (skus.data ?? []).filter((s) => s.status === "approved");
  const stocks = useQueries({
    queries: approved.map((s) => skuStockQuery(s.id, access.stock)),
  });
  const totals = stocks.map((q) => q.data ?? null);
  const status = approved.length === 0 ? "no_sku" : productStockStatus(totals);
  const batches = useStockBatches(
    { product_id: p.id, limit: 200 },
    access.stock && access.batches && approved.length > 0,
  );
  const rows = batches.data?.items ?? null;
  const next = rows?.find((b) => !b.expired && b.quantities.usable > 0);
  const sum = (f: (t: NonNullable<(typeof totals)[number]>["total"]) => number) =>
    totals.every(Boolean) ? totals.reduce((n, t) => n + f(t!.total), 0) : null;
  // Totals across packs only add up when every pack counts the same base unit.
  const oneUnit = new Set(approved.map((s) => s.base_unit)).size === 1;
  const unit = oneUnit ? approved[0]?.base_unit : undefined;

  return (
    <div className="flex flex-col gap-5">
      <section className="flex flex-wrap items-center gap-4">
        <span className="grid size-14 shrink-0 place-items-center rounded-2xl bg-brand-50 text-brand-700">
          <Package aria-hidden className="size-8" />
        </span>
        <div className="min-w-0 flex-[1_1_18rem]">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="text-2xl font-extrabold tracking-tight break-words sm:text-3xl">
              {p.display_label}
            </h1>
            {approved.map((s) => (
              <span key={s.id} className="chip bg-brand-100 px-2.5 py-0.5 text-xs text-brand-700">
                {s.stock_code}
              </span>
            ))}
            {status && (
              <span className={clsx("chip px-2.5 py-0.5 text-xs", PRODUCT_STOCK_TONE[status])}>
                {PRODUCT_STOCK_LABEL[status]}
              </span>
            )}
          </div>
          <p className="mt-1 text-sm">
            <Link to="/products/p/$productId" params={{ productId: p.id }} className="link">
              Product details, prices and packaging →
            </Link>
          </p>
        </div>
        <div className="flex w-full flex-wrap gap-2 sm:w-auto">
          {access.adjust && approved.length > 0 && (
            <Link
              to="/inventory/p/$productId/adjust"
              params={{ productId: p.id }}
              className="btn btn-outline"
            >
              <SlidersHorizontal aria-hidden className="size-4" /> Adjust stock
            </Link>
          )}
          {access.transferRequest && approved.length > 0 && (
            <Link
              to="/inventory/transfers/new"
              search={{ sku: approved[0]!.id }}
              className="btn btn-outline"
            >
              <Truck aria-hidden className="size-4" /> Request stock from main
            </Link>
          )}
        </div>
      </section>

      {access.stock && approved.length > 0 && (
        <ul
          aria-label="Stock summary"
          className="grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-line bg-line md:grid-cols-3 xl:grid-cols-5"
        >
          <Figure label="On hand" value={oneUnit ? sum((t) => t.on_hand) : null} unit={unit} />
          <Figure label="Sellable" value={oneUnit ? sum((t) => t.usable) : null} unit={unit} />
          <Figure label="Reserved" value={oneUnit ? sum((t) => t.reserved) : null} unit={unit} />
          <Figure
            label="Available to sell"
            value={oneUnit ? sum((t) => t.available_to_promise) : null}
            unit={unit}
            strong
          />
          <li className="col-span-2 flex min-w-0 flex-col gap-1 bg-white px-4 py-4 md:col-span-1">
            <span className="text-sm font-semibold">Nearest expiry</span>
            {!access.batches ? (
              <span className="text-xs text-ink-subtle">Needs batch access</span>
            ) : batches.isPending ? (
              <span className="text-2xl font-extrabold">…</span>
            ) : next ? (
              <>
                <span
                  className={clsx(
                    "text-2xl font-extrabold",
                    EXPIRY_TEXT_TONE[expiryBand(next.days_left)],
                  )}
                >
                  {formatDate(next.expires_on, next.expiry_precision)}
                </span>
                <span className="text-xs text-ink-subtle">
                  Batch {next.lot_number} at {next.branch_code} · pick first
                </span>
              </>
            ) : (
              <span className="text-xs text-ink-subtle">No sellable batch</span>
            )}
          </li>
        </ul>
      )}
      {!oneUnit && approved.length > 1 && (
        <p className="text-xs text-ink-subtle">
          Packs count in different units, so totals show per pack below.
        </p>
      )}

      <StockByBranch skus={approved} pending={skus.isPending} />
      <div className="grid min-w-0 gap-5 2xl:grid-cols-2">
        <Batches
          productId={p.id}
          skus={approved}
          rows={rows}
          error={batches.error}
          pending={batches.isPending && batches.fetchStatus !== "idle"}
        />
        <Movements skus={approved} full />
      </div>
    </div>
  );
}

function Figure({
  label,
  value,
  unit,
  strong,
}: {
  label: string;
  value: number | null;
  unit?: string;
  strong?: boolean;
}): ReactNode {
  return (
    <li className="flex min-w-0 flex-col gap-1 bg-white px-4 py-4">
      <span className="text-sm font-semibold">{label}</span>
      <span className={clsx("text-2xl font-extrabold", strong ? "text-brand-700" : "text-ink")}>
        {value == null ? "—" : formatQty(value)}{" "}
        {unit && value != null && <span className="text-base font-bold">{unit}</span>}
      </span>
    </li>
  );
}
