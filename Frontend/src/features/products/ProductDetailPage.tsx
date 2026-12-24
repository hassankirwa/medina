//! Product detail (design 2): identity and actions, summary cards, a stock card per
//! branch linking to Inventory (where stock by branch, batches and movements live, plan
//! `inventory-module`), units and packaging, the product's facts from its profile, and
//! its prices and costs (ProductPricing). Customer agreements keep their place as an
//! honest placeholder.

import { useQueries } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Package, Pencil, SlidersHorizontal, Tag, Truck } from "lucide-react";
import type { ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCatalogueAccess } from "./access";
import {
  useAllRecords,
  useRecord,
  type Barcode,
  type Brand,
  type Formulation,
  type Manufacturer,
  type Product,
  type Sku,
  type SkuUom,
} from "./api";
import { History } from "./History";
import { formatDateTime, formatQty, formatStrength, humanize, unitFactor } from "./labels";
import { PriceChangeLink } from "./pricingParts";
import {
  PricingPanelBody,
  PricingTabBody,
  SupplierCostsBody,
  WholesaleCard,
} from "./ProductPricing";
import { StockCard } from "../inventory/productStock";
import { Panel } from "./panels";
import { WarehouseHandling } from "./WarehouseHandling";
import { Loading, PhasePlaceholder, ProductsShell, StatusBadge } from "./ProductsShell";
import {
  skuStockQuery,
  useProductProfile,
  useStockBatches,
  type BatchStock,
  type ProductProfile,
  type ProductStockStatus,
} from "./stockApi";
import {
  EXPIRY_TEXT_TONE,
  PRODUCT_STOCK_LABEL,
  PRODUCT_STOCK_TONE,
  SCHEDULE_LONG,
  SCHEDULE_SHORT,
  SCHEDULE_TONE,
  expiryBand,
  formatDate,
  productStockStatus,
  type DetailTab,
} from "./stockLabels";

const TABS: Array<{ tab?: DetailTab; label: string }> = [
  { label: "Overview" },
  { tab: "pricing", label: "Pricing" },
  { tab: "suppliers", label: "Suppliers" },
  { tab: "audit", label: "Audit log" },
];

export function ProductDetailPage({ productId, tab }: { productId: string; tab?: DetailTab }) {
  const product = useRecord<Product>("products", productId);

  if (product.isPending) {
    return (
      <ProductsShell tab="browse" crumbs={[{ label: "Product" }]}>
        <Loading />
      </ProductsShell>
    );
  }
  if (product.error) {
    return (
      <ProductsShell tab="browse" crumbs={[{ label: "Product" }]}>
        <ErrorNotice error={product.error} className="mx-auto max-w-xl" />
      </ProductsShell>
    );
  }
  return (
    <ProductsShell tab="browse" crumbs={[{ label: product.data.display_label }]}>
      <Detail product={product.data} tab={tab} />
    </ProductsShell>
  );
}

function Detail({ product: p, tab }: { product: Product; tab?: DetailTab }) {
  const access = useCatalogueAccess();
  const skus = useAllRecords<Sku>("skus", { parent_id: p.id });
  // Approved SKUs carry stock; catalogue editors also see drafts in the packaging panel.
  const approved = (skus.data ?? []).filter((s) => s.status === "approved");
  const profile = useProductProfile(p.id);
  const stocks = useQueries({
    queries: approved.map((s) => skuStockQuery(s.id, access.stock)),
  });
  const status = productStockStatus(stocks.map((q) => q.data ?? null));
  const batches = useStockBatches(
    { product_id: p.id, limit: 200 },
    access.stock && access.batches && approved.length > 0,
  );
  const visibleTabs = TABS.filter((t) => t.tab !== "audit" || access.audit);

  return (
    <div className="flex flex-col gap-5">
      <Header
        product={p}
        skus={approved}
        profile={profile.data}
        stockStatus={approved.length === 0 ? "no_sku" : status}
      />

      <SummaryCards
        skus={approved}
        skusPending={skus.isPending}
        stocks={stocks.map((q) => q.data ?? null)}
        batches={batches.data?.items ?? null}
        batchesPending={batches.isPending && batches.fetchStatus !== "idle"}
      />

      <div className="flex flex-wrap items-start gap-5">
        <div className="flex min-w-0 flex-[999_1_38rem] flex-col gap-5">
          <nav aria-label="Product sections" className="min-w-0">
            <ul className="flex [scrollbar-width:none] overflow-x-auto border-b border-line">
              {visibleTabs.map((t) => {
                const on = tab === t.tab;
                return (
                  <li key={t.label} className="shrink-0">
                    <Link
                      to="/products/p/$productId"
                      params={{ productId: p.id }}
                      search={{ tab: t.tab }}
                      replace
                      aria-current={on ? "page" : undefined}
                      className={clsx(
                        "-mb-px inline-flex min-h-11 items-center border-b-2 px-3 font-semibold whitespace-nowrap transition",
                        on
                          ? "border-brand-600 text-brand-700"
                          : "border-transparent text-ink-muted hover:border-line hover:text-brand-700",
                      )}
                    >
                      {t.label}
                    </Link>
                  </li>
                );
              })}
            </ul>
          </nav>

          {tab === undefined && (
            <>
              <StockCard productId={p.id} skus={approved} pending={skus.isPending} />
              <UnitsAndPackaging skus={skus.data ?? []} pending={skus.isPending} />
              <ProductFacts product={p} profile={profile} />
              <WarehouseHandling productId={p.id} skus={approved} />
            </>
          )}
          {tab === "pricing" && (
            <Panel title="Pricing" action={<ChangePrice product={p} skus={approved} />}>
              <PricingTabBody skus={approved} />
            </Panel>
          )}
          {tab === "suppliers" && (
            <Panel title="Suppliers">
              <SupplierCostsBody skus={approved} />
            </Panel>
          )}
          {tab === "audit" && access.audit && <History objectId={p.id} />}
        </div>

        <aside
          aria-label="Product information"
          className="flex min-w-0 flex-[1_1_20rem] flex-col gap-5"
        >
          {/* The Pricing tab shows all of this in full, so the summary steps aside there. */}
          {tab !== "pricing" && (
            <Panel title="Pricing" action={<ChangePrice product={p} skus={approved} compact />}>
              <PricingPanelBody productId={p.id} skus={approved} />
            </Panel>
          )}
          <Panel title="Customer price agreements">
            <PhasePlaceholder
              title="Arrives with the customers module"
              note="Agreed prices and terms for named customers will show here."
            />
          </Panel>
          {tab !== undefined && (
            <>
              <UnitsAndPackaging skus={skus.data ?? []} pending={skus.isPending} />
              <ProductFacts product={p} profile={profile} />
            </>
          )}
        </aside>
      </div>
    </div>
  );
}

// ----------------------------------------------------------------- header

function Header({
  product: p,
  skus,
  profile,
  stockStatus,
}: {
  product: Product;
  skus: Sku[];
  profile: ProductProfile | undefined;
  stockStatus: ProductStockStatus | null;
}) {
  const access = useCatalogueAccess();
  const formulation = useRecord<Formulation>("formulations", p.formulation_id);
  const manufacturer = useRecord<Manufacturer>("manufacturers", p.manufacturer_id);
  const first = skus[0];
  const barcodes = useAllRecords<Barcode>("barcodes", { parent_id: first?.id ?? "" }, !!first);
  const f = formulation.data;
  const barcode = barcodes.data?.find((b) => b.status === "approved");
  const facts = [
    f?.ingredients.map((i) => `${i.ingredient_name} ${formatStrength(i.strength)}`).join(" + "),
    f && humanize(f.dosage_form),
    ...skus.map((s) => s.presentation),
    manufacturer.data?.name ?? (!p.manufacturer_verified ? "Manufacturer unverified" : null),
    barcode && `Barcode ${barcode.barcode}`,
  ].filter(Boolean);

  return (
    <section className="flex flex-wrap items-center gap-5">
      <span className="grid size-16 shrink-0 place-items-center rounded-2xl bg-brand-50 text-brand-700 sm:size-20">
        <Package aria-hidden className="size-9" />
      </span>
      <div className="min-w-0 flex-[1_1_18rem]">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight break-words sm:text-3xl">
            {p.display_label}
          </h1>
          {skus.map((s) => (
            <span key={s.id} className="chip bg-brand-100 px-2.5 py-0.5 text-xs text-brand-700">
              {s.stock_code}
            </span>
          ))}
          {profile?.schedule && (
            <span className={clsx("chip px-2.5 py-0.5 text-xs", SCHEDULE_TONE[profile.schedule])}>
              {SCHEDULE_SHORT[profile.schedule]}
            </span>
          )}
          {p.status === "approved" ? (
            <span
              className={clsx(
                "chip px-2.5 py-0.5 text-xs",
                stockStatus ? PRODUCT_STOCK_TONE[stockStatus] : "bg-success-50 text-success",
              )}
            >
              Active{stockStatus ? ` · ${PRODUCT_STOCK_LABEL[stockStatus]}` : ""}
            </span>
          ) : (
            <StatusBadge status={p.status} />
          )}
        </div>
        {facts.length > 0 && <p className="mt-1.5">{facts.join(" · ")}</p>}
      </div>
      <div className="flex w-full flex-wrap gap-2 sm:w-auto">
        {access.adjust && skus.length > 0 && p.status === "approved" && (
          <Link
            to="/inventory/p/$productId/adjust"
            params={{ productId: p.id }}
            className="btn btn-outline"
          >
            <SlidersHorizontal aria-hidden className="size-4" /> Adjust stock
          </Link>
        )}
        {access.transferRequest && skus.length > 0 && p.status === "approved" && (
          <Link
            to="/inventory/transfers/new"
            search={{ sku: skus[0]!.id }}
            className="btn btn-outline"
          >
            <Truck aria-hidden className="size-4" /> Request stock from main
          </Link>
        )}
        <ChangePrice product={p} skus={skus} />
        {access.draft && p.status !== "inactive" && (
          <Link
            to="/products/p/$productId/edit"
            params={{ productId: p.id }}
            className="btn btn-primary"
          >
            <Pencil aria-hidden className="size-4" /> Edit product
          </Link>
        )}
        {access.draft && p.status === "inactive" && (
          <Link
            to="/products/catalogue/$collection/$recordId"
            params={{ collection: "products", recordId: p.id }}
            className="btn btn-outline"
          >
            <Pencil aria-hidden className="size-4" /> Catalogue record
          </Link>
        )}
      </div>
    </section>
  );
}

/** "Change price": drafts a price change request (`pricing.manage`, BD-42). */
function ChangePrice({
  product: p,
  skus,
  compact,
}: {
  product: Product;
  skus: Sku[];
  compact?: boolean;
}) {
  const access = useCatalogueAccess();
  if (!access.priceManage || skus.length === 0 || p.status !== "approved") return null;
  return compact ? (
    <PriceChangeLink productId={p.id} className="link text-sm">
      Change →
    </PriceChangeLink>
  ) : (
    <PriceChangeLink productId={p.id} className="btn btn-outline">
      <Tag aria-hidden className="size-4" /> Change price
    </PriceChangeLink>
  );
}

// ------------------------------------------------------------------ cards

function SummaryCards({
  skus,
  skusPending,
  stocks,
  batches,
  batchesPending,
}: {
  skus: Sku[];
  skusPending: boolean;
  stocks: Array<{
    total: { usable: number; on_hand: number; reserved: number; available_to_promise: number };
  } | null>;
  batches: BatchStock[] | null;
  batchesPending: boolean;
}) {
  const access = useCatalogueAccess();
  const next = batches?.find((b) => !b.expired && b.quantities.usable > 0);
  const days = next?.days_left;
  return (
    <ul
      aria-label="Summary"
      className="grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-line bg-line lg:grid-cols-4"
    >
      <Card label="Available to sell (all my branches)">
        {!access.stock ? (
          <Note>Needs stock access</Note>
        ) : skusPending ? (
          <Value>…</Value>
        ) : skus.length === 0 ? (
          <Note>No approved SKU yet: it can&apos;t be stocked.</Note>
        ) : (
          skus.map((s, i) => {
            const t = stocks[i]?.total;
            return (
              <div key={s.id}>
                <Value>
                  {t ? formatQty(t.available_to_promise) : "…"}{" "}
                  <span className="text-base font-bold">{s.base_unit}</span>
                </Value>
                <Note>
                  {t ? `${formatQty(t.reserved)} reserved · ${formatQty(t.on_hand)} on hand` : ""}
                  {skus.length > 1 ? ` · ${s.presentation}` : ""}
                </Note>
              </div>
            );
          })
        )}
      </Card>
      <Card label="Wholesale price">
        <WholesaleCard skus={skus} skusPending={skusPending} />
      </Card>
      <Card label="Sold last 30 days">
        <Note>Arrives with sales orders</Note>
      </Card>
      <Card label="Nearest expiry">
        {!(access.stock && access.batches) ? (
          <Note>Needs batch access</Note>
        ) : batchesPending ? (
          <Value>…</Value>
        ) : next ? (
          <>
            <Value className={days != null ? EXPIRY_TEXT_TONE[expiryBand(days)] : undefined}>
              {formatDate(next.expires_on, next.expiry_precision)}
            </Value>
            <Note>
              Batch {next.lot_number} at {next.branch_code} · pick first (FEFO)
            </Note>
          </>
        ) : (
          <Note>No sellable batch</Note>
        )}
      </Card>
    </ul>
  );
}

function Card({ label, children }: { label: string; children: ReactNode }) {
  return (
    <li className="flex min-w-0 flex-col gap-1 bg-white px-3 py-3 sm:px-4 sm:py-4">
      <span className="text-sm font-semibold">{label}</span>
      {children}
    </li>
  );
}

function Value({ children, className }: { children: ReactNode; className?: string }) {
  return <p className={clsx("text-2xl font-extrabold text-ink", className)}>{children}</p>;
}

function Note({ children }: { children: ReactNode }) {
  return <p className="text-xs text-ink-subtle">{children}</p>;
}

// ------------------------------------------------------ units & packaging

function UnitsAndPackaging({ skus, pending }: { skus: Sku[]; pending: boolean }) {
  return (
    <Panel title="Units & packaging">
      {pending ? (
        <Loading />
      ) : skus.length === 0 ? (
        <p className="text-sm text-ink-subtle">No SKU yet.</p>
      ) : (
        <div className="flex flex-col gap-4">
          {skus.map((s) => (
            <SkuUnits key={s.id} sku={s} titled={skus.length > 1} />
          ))}
        </div>
      )}
    </Panel>
  );
}

function SkuUnits({ sku, titled }: { sku: Sku; titled: boolean }) {
  const uoms = useAllRecords<SkuUom>("uoms", { parent_id: sku.id });
  const units = (uoms.data ?? [])
    .filter((u) => u.status === "approved")
    .sort((a, b) => b.numerator / b.denominator - a.numerator / a.denominator);
  const buy = units.filter((u) => u.can_purchase).map((u) => u.unit_code);
  const sell = units.filter((u) => u.can_sell);
  const smallest = sell[sell.length - 1]?.unit_code ?? sku.base_unit;
  return (
    <div>
      {titled && (
        <p className="mb-1.5 text-sm font-semibold text-ink">
          {sku.stock_code} · {sku.presentation}
          {sku.status !== "approved" && (
            <>
              {" "}
              <StatusBadge status={sku.status} />
            </>
          )}
        </p>
      )}
      {uoms.isPending ? (
        <p className="text-sm">…</p>
      ) : (
        <>
          <ul aria-label={`Units of ${sku.stock_code}`} className="flex flex-col gap-1.5">
            {units.map((u, i) => (
              <li key={u.id} className="flex flex-wrap items-center gap-1.5 text-sm font-semibold">
                <span
                  className={clsx(
                    "chip px-2.5 py-0.5 text-xs",
                    i === 0 ? "bg-brand-600 text-white" : "bg-brand-100 text-brand-700",
                  )}
                >
                  1 {u.unit_code}
                </span>
                =
                <span className="chip bg-brand-50 px-2.5 py-0.5 text-xs text-brand-700">
                  {unitFactor(u)} {sku.base_unit}
                </span>
              </li>
            ))}
            {units.length === 0 && <li className="text-sm">Counted in {sku.base_unit} only.</li>}
          </ul>
          <dl className="mt-2 text-sm">
            <Kv k="Counted in (base unit)" v={sku.base_unit} />
            <Kv k="Order unit" v={buy.length ? buy.join(", ") : sku.base_unit} />
            <Kv k="Smallest selling unit" v={smallest} />
            {sku.contents && (
              <Kv k="Contents" v={`${sku.contents.amount} ${sku.contents.unit} each`} />
            )}
          </dl>
        </>
      )}
    </div>
  );
}

function Kv({ k, v }: { k: string; v: ReactNode }) {
  return (
    <div className="flex justify-between gap-3 border-b border-line/60 py-1.5 last:border-0">
      <dt className="text-ink-muted">{k}</dt>
      <dd className="text-right font-semibold text-ink">{v ?? "—"}</dd>
    </div>
  );
}

// ----------------------------------------------------------- product facts

function ProductFacts({
  product: p,
  profile,
}: {
  product: Product;
  profile: ReturnType<typeof useProductProfile>;
}) {
  const formulation = useRecord<Formulation>("formulations", p.formulation_id);
  const manufacturer = useRecord<Manufacturer>("manufacturers", p.manufacturer_id);
  const brand = useRecord<Brand>("brands", p.brand_id);
  const f = formulation.data;
  const pr = profile.data;
  const notFound = profile.error?.status === 404;
  return (
    <Panel title="Product facts">
      <dl className="text-sm">
        {f && (
          <Kv
            k={`Active ingredients (${f.ingredients.length})`}
            v={f.ingredients
              .map((i) => `${i.ingredient_name} ${formatStrength(i.strength)}`)
              .join(" + ")}
          />
        )}
        {f && (
          <Kv
            k="Form"
            v={`${humanize(f.dosage_form)} · ${humanize(f.route)}${
              f.release_type !== "not_applicable" && f.release_type !== "immediate"
                ? ` · ${humanize(f.release_type)}`
                : ""
            }`}
          />
        )}
        {!f && p.kind !== "medicine" && <Kv k="Kind" v={humanize(p.kind)} />}
        <Kv k="Category" v={pr?.category?.name ?? "Not set"} />
        <Kv k="Schedule" v={pr?.schedule ? SCHEDULE_LONG[pr.schedule] : "Not set"} />
        <Kv k="PPB registration no." v={pr?.ppb_registration_number ?? "Not set"} />
        <Kv k="Storage" v={pr?.storage_instructions ?? "Not set"} />
        <Kv k="Cold chain" v={pr ? (pr.cold_chain ? "Yes · 2–8 °C" : "No") : "—"} />
        <Kv
          k="General sale"
          v={pr ? (pr.general_sale ? "Yes · retail outlets may buy it" : "No") : "—"}
        />
        {p.atc_code && <Kv k="ATC code" v={p.atc_code} />}
        <Kv k="Brand" v={brand.data?.name ?? (p.brand_id ? "…" : "None")} />
        <Kv
          k="Manufacturer"
          v={
            manufacturer.data
              ? `${manufacturer.data.name}${manufacturer.data.country_code ? ` (${manufacturer.data.country_code})` : ""}`
              : p.manufacturer_verified
                ? "…"
                : `Unverified: ${p.original_label ?? "—"}`
          }
        />
        <Kv
          k="Main supplier"
          v={<span className="font-normal text-ink-subtle">Not recorded yet</span>}
        />
      </dl>
      {profile.isPending && <p className="mt-2 text-xs">Loading profile…</p>}
      {profile.error && !notFound && <ErrorNotice error={profile.error} className="mt-2" />}
      {notFound && (
        <p className="mt-2 text-xs text-ink-subtle">
          The profile shows once the product is approved.
        </p>
      )}
      {pr && pr.version > 0 && pr.updated_at && (
        <p className="mt-2 text-xs text-ink-subtle">
          Profile last changed {formatDateTime(pr.updated_at)} by{" "}
          {pr.updated_by_you ? "you" : "another user"}.
        </p>
      )}
      {pr && pr.version === 0 && (
        <p className="mt-2 text-xs text-ink-subtle">No profile facts recorded yet.</p>
      )}
    </Panel>
  );
}
