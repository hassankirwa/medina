//! Product detail (design 2): identity and actions, summary cards, stock by
//! branch with reorder status, batches in pick (FEFO) order, recent movements,
//! units and packaging, the product's facts from its profile, and its prices and
//! costs (ProductPricing). Sales and customer agreements keep their place as
//! honest placeholders.

import { useQueries } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Package, Pencil, SlidersHorizontal, Tag, Truck } from "lucide-react";
import { useState, type ReactNode } from "react";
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
import { Loading, PhasePlaceholder, ProductsShell, StatusBadge } from "./ProductsShell";
import { ReorderRuleDialog } from "./ReorderRuleDialog";
import {
  skuStockQuery,
  useProductProfile,
  useSkuMovements,
  useSkuStock,
  useStockBatches,
  type BatchStock,
  type BranchStock,
  type ProductProfile,
  type ProductStockStatus,
} from "./stockApi";
import {
  BRANCH_STOCK_TONE,
  EXPIRY_TEXT_TONE,
  PRODUCT_STOCK_LABEL,
  PRODUCT_STOCK_TONE,
  SCHEDULE_LONG,
  SCHEDULE_SHORT,
  SCHEDULE_TONE,
  batchRowKey,
  branchStockLabel,
  daysLeftLabel,
  expiryBand,
  fefoOrder,
  formatDate,
  movementTitle,
  movementTone,
  pickLabel,
  signedQty,
  topUpQuantity,
  productStockStatus,
  type DetailTab,
} from "./stockLabels";

const TABS: Array<{ tab?: DetailTab; label: string }> = [
  { label: "Overview" },
  { tab: "stock", label: "Stock & batches" },
  { tab: "pricing", label: "Pricing" },
  { tab: "suppliers", label: "Suppliers" },
  { tab: "movements", label: "Movements" },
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

          {(tab === undefined || tab === "stock") && (
            <>
              <StockByBranch skus={approved} pending={skus.isPending} />
              <Batches
                productId={p.id}
                skus={approved}
                rows={batches.data?.items ?? null}
                error={batches.error}
                pending={batches.isPending && batches.fetchStatus !== "idle"}
                limit={tab === "stock" ? undefined : 6}
              />
            </>
          )}
          {(tab === undefined || tab === "movements") && (
            <Movements productId={p.id} skus={approved} full={tab === "movements"} />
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
          <UnitsAndPackaging skus={skus.data ?? []} pending={skus.isPending} />
          <ProductFacts product={p} profile={profile} />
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
            to="/products/p/$productId/adjust"
            params={{ productId: p.id }}
            className="btn btn-outline"
          >
            <SlidersHorizontal aria-hidden className="size-4" /> Adjust stock
          </Link>
        )}
        {access.transferRequest && skus.length > 0 && p.status === "approved" && (
          <Link
            to="/products/transfers/new"
            search={{ sku: skus[0]!.id }}
            className="btn btn-outline"
          >
            <Truck aria-hidden className="size-4" /> Transfer to branch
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

function Panel({
  title,
  action,
  children,
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-label={title} className="glass min-w-0 px-4 py-4 sm:px-5">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-lg font-bold">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

function Th({ children, right }: { children: ReactNode; right?: boolean }) {
  return (
    <th
      className={clsx(
        "border-b border-line px-3 py-2.5 whitespace-nowrap",
        right ? "text-right" : "text-left",
      )}
    >
      {children}
    </th>
  );
}

function Td({
  children,
  right,
  className,
}: {
  children: ReactNode;
  right?: boolean;
  className?: string;
}) {
  return (
    <td className={clsx("px-3 py-2.5 whitespace-nowrap", right && "text-right", className)}>
      {children}
    </td>
  );
}

const tableBox = "overflow-x-auto rounded-control border border-line bg-white/80";
const thead = "bg-brand-50/70 text-xs font-semibold text-ink-muted";

// ------------------------------------------------------- stock by branch

function StockByBranch({ skus, pending }: { skus: Sku[]; pending: boolean }) {
  const access = useCatalogueAccess();
  return (
    <Panel title="Stock by branch">
      {!access.stock ? (
        <p className="text-sm text-ink-subtle">
          Stock figures need stock access at a branch. Ask your administrator if you need it.
        </p>
      ) : pending ? (
        <Loading />
      ) : skus.length === 0 ? (
        <p className="text-sm text-ink-subtle">
          No approved SKU yet, so nothing can be stocked. A catalogue editor adds one under
          Catalogue records.
        </p>
      ) : (
        <div className="flex flex-col gap-4">
          {skus.map((s) => (
            <SkuStockTable key={s.id} sku={s} titled={skus.length > 1} />
          ))}
          <p className="text-xs text-ink-subtle">
            Sellable is available stock of batches not expired. Reserved stock arrives with sales
            orders.
          </p>
        </div>
      )}
    </Panel>
  );
}

function SkuStockTable({ sku, titled }: { sku: Sku; titled: boolean }) {
  const stock = useSkuStock(sku.id);
  const [editing, setEditing] = useState<BranchStock | null>(null);
  if (stock.isPending) return <Loading />;
  if (stock.error) return <ErrorNotice error={stock.error} />;
  const { branches, total } = stock.data;
  const anyRuleManager = branches.some((b) => b.can_manage_rule);
  const updated = new Date(stock.dataUpdatedAt).toISOString();
  return (
    <div className="flex flex-col gap-2">
      <p className="flex flex-wrap items-center gap-x-3 text-sm">
        {titled && <span className="font-semibold text-ink">{sku.display_label}</span>}
        <span>
          In {sku.base_unit} · {sku.stock_code}
        </span>
        <span className="text-success">● Read {formatDateTime(updated)}</span>
      </p>
      <div className={tableBox}>
        <table className="w-full min-w-[48rem] border-collapse text-sm">
          <caption className="sr-only">Stock of {sku.display_label} by branch</caption>
          <thead className={thead}>
            <tr>
              <Th>Branch</Th>
              <Th right>On hand</Th>
              <Th right>Not sellable</Th>
              <Th right>Sellable</Th>
              <Th right>Reserved</Th>
              <Th right>Available to sell</Th>
              <Th right>Reorder at</Th>
              <Th right>Max</Th>
              <Th>Status</Th>
              {anyRuleManager && <Th>Rule</Th>}
            </tr>
          </thead>
          <tbody>
            {branches.map((b) => {
              const q = b.quantities;
              const top = topUpQuantity(b);
              return (
                <tr key={b.branch_id} className="border-b border-line/70 last:border-0">
                  <Td className="font-semibold text-ink">{b.branch_name}</Td>
                  <Td right>{formatQty(q.on_hand)}</Td>
                  <Td right>{formatQty(q.on_hand - q.usable)}</Td>
                  <Td right>{formatQty(q.usable)}</Td>
                  <Td right>{formatQty(q.reserved)}</Td>
                  <Td right className="font-bold text-ink">
                    {formatQty(q.available_to_promise)}
                  </Td>
                  <Td right>{b.reorder_rule ? formatQty(b.reorder_rule.reorder_at) : "—"}</Td>
                  <Td right>{b.reorder_rule ? formatQty(b.reorder_rule.max) : "—"}</Td>
                  <Td>
                    <span
                      className={clsx("chip px-2.5 py-0.5 text-xs", BRANCH_STOCK_TONE[b.status])}
                    >
                      {branchStockLabel(b)}
                      {top != null && ` · top up ${formatQty(top)}`}
                    </span>
                  </Td>
                  {anyRuleManager && (
                    <Td>
                      {b.can_manage_rule && (
                        <button
                          type="button"
                          className="link text-sm"
                          onClick={() => setEditing(b)}
                          aria-label={`${b.reorder_rule ? "Change" : "Set"} reorder rule at ${b.branch_name}`}
                        >
                          {b.reorder_rule ? "Change" : "Set rule"}
                        </button>
                      )}
                    </Td>
                  )}
                </tr>
              );
            })}
          </tbody>
          {branches.length > 1 && (
            <tfoot className="bg-brand-50/40 font-semibold text-ink">
              <tr>
                <Td>All my branches</Td>
                <Td right>{formatQty(total.on_hand)}</Td>
                <Td right>{formatQty(total.on_hand - total.usable)}</Td>
                <Td right>{formatQty(total.usable)}</Td>
                <Td right>{formatQty(total.reserved)}</Td>
                <Td right>{formatQty(total.available_to_promise)}</Td>
                <Td> </Td>
                <Td> </Td>
                <Td> </Td>
                {anyRuleManager && <Td> </Td>}
              </tr>
            </tfoot>
          )}
        </table>
      </div>
      {editing && (
        <ReorderRuleDialog
          key={editing.branch_id}
          open
          onOpenChange={(o) => !o && setEditing(null)}
          skuId={sku.id}
          skuLabel={sku.display_label}
          baseUnit={sku.base_unit}
          row={editing}
        />
      )}
    </div>
  );
}

// ---------------------------------------------------------------- batches

function Batches({
  skus,
  rows,
  error,
  pending,
  limit,
}: {
  productId: string;
  skus: Sku[];
  rows: BatchStock[] | null;
  error: unknown;
  pending: boolean;
  limit?: number;
}) {
  const access = useCatalogueAccess();
  const can = access.stock && access.batches;
  const order = rows ? fefoOrder(rows) : new Map();
  const shown = rows && limit ? rows.slice(0, limit) : (rows ?? []);
  return (
    <Panel
      title="Batches"
      action={
        can && (
          <Link to="/products/batches" className="link text-sm">
            All batches &amp; expiry →
          </Link>
        )
      }
    >
      {!can ? (
        <p className="text-sm text-ink-subtle">Batches need stock and batch access at a branch.</p>
      ) : skus.length === 0 ? (
        <p className="text-sm text-ink-subtle">No approved SKU, so no batches.</p>
      ) : error ? (
        <ErrorNotice error={error} />
      ) : pending || !rows ? (
        <Loading />
      ) : rows.length === 0 ? (
        <p className="text-sm text-ink-subtle">No batch of this product is in stock.</p>
      ) : (
        <>
          <div className={tableBox}>
            <table className="w-full min-w-[44rem] border-collapse text-sm">
              <caption className="sr-only">Batches in pick order</caption>
              <thead className={thead}>
                <tr>
                  <Th>Batch</Th>
                  {skus.length > 1 && <Th>Pack</Th>}
                  <Th>Location</Th>
                  <Th right>Qty</Th>
                  <Th>Received</Th>
                  <Th>Expiry</Th>
                  <Th>Pick order</Th>
                </tr>
              </thead>
              <tbody>
                {shown.map((b) => {
                  const pick = order.get(batchRowKey(b));
                  const band = expiryBand(b.days_left);
                  return (
                    <tr key={batchRowKey(b)} className="border-b border-line/70 last:border-0">
                      <Td className="font-mono">{b.lot_number}</Td>
                      {skus.length > 1 && <Td>{b.stock_code}</Td>}
                      <Td>
                        {b.branch_name} · <span className="text-ink-subtle">{b.location_code}</span>
                      </Td>
                      <Td right>
                        <span className="font-semibold text-ink">
                          {formatQty(b.quantities.on_hand)}
                        </span>{" "}
                        <span className="text-xs text-ink-subtle">{b.base_unit}</span>
                        {b.quantities.reserved > 0 && (
                          <span className="block text-xs text-ink-subtle">
                            {formatQty(b.quantities.reserved)} reserved
                          </span>
                        )}
                      </Td>
                      <Td>{b.first_received_at ? formatDate(b.first_received_at) : "—"}</Td>
                      <Td className={EXPIRY_TEXT_TONE[band]}>
                        {formatDate(b.expires_on, b.expiry_precision)}
                        <span className="block text-xs font-normal text-ink-subtle">
                          {daysLeftLabel(b.days_left)}
                        </span>
                      </Td>
                      <Td>
                        <span
                          className={clsx(
                            "chip px-2.5 py-0.5 text-xs",
                            pick?.kind === "pick" && pick.rank === 1
                              ? "bg-brand-100 text-brand-700"
                              : pick?.kind === "pick"
                                ? "bg-line/60 text-ink-muted"
                                : pick?.kind === "expired"
                                  ? "bg-danger-50 text-danger"
                                  : "bg-warning-50 text-warning",
                          )}
                        >
                          {pickLabel(pick)}
                        </span>
                      </Td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <p className="mt-2 text-xs text-ink-subtle">
            Pick order is per branch, soonest expiry first.
            {limit && rows.length > limit ? ` Showing ${limit} of ${rows.length} rows.` : ""}{" "}
            Supplier per batch is not shown yet.
          </p>
        </>
      )}
    </Panel>
  );
}

// -------------------------------------------------------------- movements

function Movements({ productId, skus, full }: { productId: string; skus: Sku[]; full: boolean }) {
  const access = useCatalogueAccess();
  const [skuId, setSkuId] = useState<string | null>(null);
  const sku = skus.find((s) => s.id === skuId) ?? skus[0];
  return (
    <Panel
      title={full ? "Stock movements" : "Recent stock movements"}
      action={
        !full &&
        access.stock &&
        sku && (
          <Link
            to="/products/p/$productId"
            params={{ productId }}
            search={{ tab: "movements" }}
            className="link text-sm"
          >
            All movements →
          </Link>
        )
      }
    >
      {!access.stock ? (
        <p className="text-sm text-ink-subtle">Movements need stock access at a branch.</p>
      ) : !sku ? (
        <p className="text-sm text-ink-subtle">No approved SKU, so no movements.</p>
      ) : (
        <>
          {skus.length > 1 && (
            <label className="mb-3 flex flex-wrap items-center gap-2 text-sm">
              <span className="font-semibold text-ink">Pack</span>
              <select
                className="min-h-10 rounded-control border border-line bg-white px-3 text-ink"
                value={sku.id}
                onChange={(e) => setSkuId(e.target.value)}
              >
                {skus.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.stock_code} · {s.presentation}
                  </option>
                ))}
              </select>
            </label>
          )}
          <MovementList key={sku.id} sku={sku} full={full} />
        </>
      )}
    </Panel>
  );
}

function MovementList({ sku, full }: { sku: Sku; full: boolean }) {
  const moves = useSkuMovements(sku.id, true, full ? 25 : 5);
  if (moves.isPending) return <Loading />;
  if (moves.error) return <ErrorNotice error={moves.error} />;
  const items = moves.data.pages.flatMap((p) => p.items);
  if (items.length === 0)
    return <p className="text-sm text-ink-subtle">No stock has moved for this pack yet.</p>;
  return (
    <>
      <ul aria-label="Movements" className="divide-y divide-line/70">
        {items.map((m) => (
          <li key={m.posting_id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-2.5">
            <span
              className={clsx(
                "chip min-w-14 justify-center px-2.5 py-0.5 text-xs",
                movementTone(m),
              )}
            >
              {signedQty(m.net_quantity)}
            </span>
            <div className="min-w-0 flex-[1_1_14rem]">
              <p className="font-semibold text-ink">{movementTitle(m)}</p>
              <p className="text-xs">
                {m.posted_by_name} · {m.branch_code}
                {m.reverses_posting_id && " · reversal"}
              </p>
            </div>
            <time dateTime={m.posted_at} className="text-sm text-ink-subtle">
              {formatDateTime(m.posted_at)}
            </time>
          </li>
        ))}
      </ul>
      {full && moves.hasNextPage && (
        <div className="mt-3 flex justify-center">
          <button
            type="button"
            className="btn btn-outline"
            disabled={moves.isFetchingNextPage}
            onClick={() => void moves.fetchNextPage()}
          >
            Show older movements
          </button>
        </div>
      )}
      <p className="mt-2 text-xs text-ink-subtle">Quantities in {sku.base_unit}.</p>
    </>
  );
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
