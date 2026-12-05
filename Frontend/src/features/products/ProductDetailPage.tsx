//! Product detail (Appendix A.5, F2.7): identity, strength, packs, barcodes,
//! aliases, and stock by location and batch at the working branch.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Boxes, ExternalLink, Package } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { workingBranch } from "../me/access";
import {
  useAllRecords,
  useRecord,
  useSkuBalances,
  type Alias,
  type Barcode,
  type Brand,
  type Formulation,
  type Manufacturer,
  type Product,
  type Sku,
  type SkuUom,
} from "./api";
import { History } from "./History";
import { formatQty, formatStrength, humanize, unitFactor } from "./labels";
import { Facts, Loading, ProductsShell, StatusBadge } from "./ProductsShell";
import { useCatalogueAccess } from "./access";
import { canAt } from "./stockAdjust";

export function ProductDetailPage({ productId }: { productId: string }) {
  const product = useRecord<Product>("products", productId);
  const access = useCatalogueAccess();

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
  const p = product.data;
  return (
    <ProductsShell tab="browse" crumbs={[{ label: p.display_label }]}>
      <div className="mx-auto max-w-5xl space-y-6">
        <section className="glass px-5 py-6 sm:px-8">
          <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div className="min-w-0">
              <p className="text-sm font-bold tracking-wide text-brand-600 uppercase">
                {humanize(p.kind)}
              </p>
              <h1 className="mt-1 text-2xl font-extrabold tracking-tight sm:text-3xl">
                {p.display_label}
              </h1>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <StatusBadge status={p.status} />
              {access.steward && (
                <Link
                  to="/products/catalogue/$collection/$recordId"
                  params={{ collection: "products", recordId: p.id }}
                  className="btn btn-outline min-h-10 px-4 text-sm"
                >
                  <ExternalLink aria-hidden className="size-4" /> Catalogue record
                </Link>
              )}
            </div>
          </div>
          <div className="mt-6">
            <Identity product={p} />
          </div>
        </section>

        <Skus product={p} />

        <OwnerAliases ownerId={p.id} title="Product aliases" />

        {access.audit && <History objectId={p.id} />}
      </div>
    </ProductsShell>
  );
}

function Identity({ product: p }: { product: Product }) {
  const formulation = useRecord<Formulation>("formulations", p.formulation_id);
  const manufacturer = useRecord<Manufacturer>("manufacturers", p.manufacturer_id);
  const brand = useRecord<Brand>("brands", p.brand_id);
  const f = formulation.data;
  const d = p.device_attributes;
  return (
    <Facts
      rows={[
        ...(p.kind === "medicine"
          ? ([
              [
                "Ingredients",
                f ? (
                  <ul>
                    {f.ingredients.map((i) => (
                      <li key={i.ingredient_id}>
                        <span className="font-semibold">{i.ingredient_name}</span>{" "}
                        {formatStrength(i.strength)}
                      </li>
                    ))}
                  </ul>
                ) : formulation.isPending && p.formulation_id ? (
                  "…"
                ) : null,
              ],
              ["Form", f ? `${humanize(f.dosage_form)} · ${humanize(f.route)}` : null],
              [
                "Release",
                f && f.release_type !== "not_applicable" ? humanize(f.release_type) : null,
              ],
              ["ATC code", p.atc_code],
            ] as Array<[string, React.ReactNode]>)
          : []),
        ["Brand", brand.data?.name ?? null],
        [
          "Manufacturer",
          manufacturer.data ? (
            <>
              {manufacturer.data.name}
              {manufacturer.data.country_code && ` (${manufacturer.data.country_code})`}
            </>
          ) : null,
        ],
        ...(!p.manufacturer_verified
          ? ([
              [
                "Source wording",
                <span key="u">
                  {p.original_label} <em>(manufacturer unverified)</em>
                </span>,
              ],
            ] as Array<[string, React.ReactNode]>)
          : []),
        ...(d
          ? ([
              ["Size", d.size],
              ["Capacity", d.capacity ? `${d.capacity.amount} ${d.capacity.unit}` : null],
              ["Gauge", d.gauge != null ? `${d.gauge} G` : null],
              ["Sterile", d.sterile == null ? null : d.sterile ? "Yes" : "No"],
              [
                "Needle included",
                d.needle_included == null ? null : d.needle_included ? "Yes" : "No",
              ],
            ] as Array<[string, React.ReactNode]>)
          : []),
      ]}
    />
  );
}

function Skus({ product }: { product: Product }) {
  const skus = useAllRecords<Sku>("skus", { parent_id: product.id });
  const mine = skus.data ?? [];
  return (
    <section aria-labelledby="skus-heading" className="space-y-3">
      <h2 id="skus-heading" className="text-xl font-bold">
        Packs (SKUs)
      </h2>
      {skus.isPending ? (
        <Loading />
      ) : skus.error ? (
        <ErrorNotice error={skus.error} />
      ) : mine.length === 0 ? (
        <p className="glass px-5 py-4">No SKU yet. A steward adds one under Catalogue → SKUs.</p>
      ) : (
        mine.map((s) => <SkuCard key={s.id} sku={s} />)
      )}
    </section>
  );
}

function SkuCard({ sku }: { sku: Sku }) {
  const access = useCatalogueAccess();
  const uoms = useAllRecords<SkuUom>("uoms", { parent_id: sku.id });
  const barcodes = useAllRecords<Barcode>("barcodes", { parent_id: sku.id });
  return (
    <article className="glass px-5 py-5 sm:px-7">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="flex items-start gap-3">
          <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-brand-100 text-brand-700">
            <Package aria-hidden className="size-5" />
          </span>
          <div>
            <h3 className="font-bold text-ink">{sku.display_label}</h3>
            <p className="text-sm">
              {sku.stock_code} · counted in {sku.base_unit}
              {sku.contents && ` · ${sku.contents.amount} ${sku.contents.unit} each`}
            </p>
          </div>
        </div>
        <StatusBadge status={sku.status} />
      </div>

      <div className="mt-4 grid gap-4 lg:grid-cols-2">
        <div>
          <h4 className="mb-2 text-sm font-bold tracking-wide text-ink-subtle uppercase">Units</h4>
          {uoms.data && uoms.data.length > 0 ? (
            <ul className="divide-y divide-line rounded-control border border-line bg-white/70">
              {uoms.data.map((u) => (
                <li
                  key={u.id}
                  className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
                >
                  <span>
                    <span className="font-semibold text-ink">1 {u.unit_code}</span> ={" "}
                    {unitFactor(u)} {sku.base_unit}
                    {u.order_multiple > 1 && `, in multiples of ${u.order_multiple}`}
                  </span>
                  <span className="flex gap-1.5">
                    {u.can_sell && <Tag>Sell</Tag>}
                    {u.can_purchase && <Tag>Buy</Tag>}
                    {u.status !== "approved" && <StatusBadge status={u.status} />}
                  </span>
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-sm text-ink-subtle">
              {uoms.isPending ? "…" : "Only the base unit."}
            </p>
          )}
        </div>
        <div>
          <h4 className="mb-2 text-sm font-bold tracking-wide text-ink-subtle uppercase">
            Barcodes
          </h4>
          {barcodes.data && barcodes.data.length > 0 ? (
            <ul className="divide-y divide-line rounded-control border border-line bg-white/70">
              {barcodes.data.map((b) => (
                <li
                  key={b.id}
                  className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
                >
                  <span className="font-mono text-ink">{b.barcode}</span>
                  <span className="flex items-center gap-1.5 text-sm">
                    {b.symbology.toUpperCase()} on {b.unit_code}
                    {b.status !== "approved" && <StatusBadge status={b.status} />}
                  </span>
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-sm text-ink-subtle">{barcodes.isPending ? "…" : "None."}</p>
          )}
        </div>
      </div>

      <OwnerAliases ownerId={sku.id} title="SKU aliases" compact />

      {access.stock && <SkuStock sku={sku} />}
    </article>
  );
}

function SkuStock({ sku }: { sku: Sku }) {
  const me = useCurrentMe();
  const access = useCatalogueAccess();
  const branch = workingBranch(me);
  const balances = useSkuBalances(branch?.id ?? null, sku.id, sku.status === "approved");
  if (!branch) return <p className="mt-4 text-sm">Choose a working branch to see stock.</p>;
  if (sku.status !== "approved") return null;
  const rows = balances.data ?? [];
  const available = rows.filter((r) => r.usable).reduce((n, r) => n + r.quantity, 0);
  const onHand = rows.reduce((n, r) => n + r.quantity, 0);
  return (
    <div className="mt-5">
      <h4 className="mb-2 flex items-center gap-2 text-sm font-bold tracking-wide text-ink-subtle uppercase">
        <Boxes aria-hidden className="size-4" /> Stock at {branch.name}
      </h4>
      {canAt(me, branch.id, "inventory.adjust.post") && (
        <Link
          to="/products/p/$productId/adjust"
          params={{ productId: sku.product_id }}
          search={{ branch: branch.id, sku: sku.id }}
          className="btn btn-outline mb-3 min-h-10 px-4 text-sm"
        >
          Adjust stock
        </Link>
      )}
      {balances.isPending ? (
        <Loading />
      ) : balances.error ? (
        <ErrorNotice error={balances.error} />
      ) : rows.length === 0 ? (
        <p className="text-sm text-ink-subtle">No stock here.</p>
      ) : (
        <>
          <p className="mb-2 text-sm">
            <span className="text-lg font-extrabold text-success">{formatQty(available)}</span>{" "}
            available · {formatQty(onHand)} on hand ({sku.base_unit})
          </p>
          <div className="overflow-x-auto rounded-control border border-line bg-white/70">
            <table className="w-full min-w-[32rem] text-sm">
              <caption className="sr-only">Stock by location and batch</caption>
              <thead className="text-left text-xs tracking-wide text-ink-subtle uppercase">
                <tr>
                  <th className="px-3 py-2">Location</th>
                  <th className="px-3 py-2">State</th>
                  {access.batches && <th className="px-3 py-2">Batch</th>}
                  {access.batches && <th className="px-3 py-2">Expires</th>}
                  <th className="px-3 py-2 text-right">Quantity</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {rows.map((r) => (
                  <tr key={`${r.location_id}-${r.batch_id}-${r.bucket}`}>
                    <td className="px-3 py-2 font-semibold text-ink">{r.location_code}</td>
                    <td className="px-3 py-2">
                      <span
                        className={clsx(
                          "chip px-2 py-0.5 text-xs",
                          r.usable
                            ? "bg-success-50 text-success"
                            : r.bucket === "quarantine"
                              ? "bg-warning-50 text-warning"
                              : "bg-danger-50 text-danger",
                        )}
                      >
                        {r.expired && r.bucket === "available" ? "Expired" : humanize(r.bucket)}
                      </span>
                    </td>
                    {access.batches && <td className="px-3 py-2">{r.batch?.lot_number ?? "—"}</td>}
                    {access.batches && (
                      <td className="px-3 py-2">
                        {r.batch
                          ? r.batch.expiry_precision === "month"
                            ? r.batch.expires_on.slice(0, 7)
                            : r.batch.expires_on
                          : "—"}
                      </td>
                    )}
                    <td className="px-3 py-2 text-right font-bold text-ink">
                      {formatQty(r.quantity)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
    </div>
  );
}

function OwnerAliases({
  ownerId,
  title,
  compact,
}: {
  ownerId: string;
  title: string;
  compact?: boolean;
}) {
  const aliases = useAllRecords<Alias>("aliases", { parent_id: ownerId });
  if (!aliases.data || aliases.data.length === 0) return null;
  return (
    <section className={compact ? "mt-4" : "glass px-5 py-5 sm:px-7"}>
      <h4
        className={
          compact
            ? "mb-2 text-sm font-bold tracking-wide text-ink-subtle uppercase"
            : "mb-3 text-xl font-bold text-ink"
        }
      >
        {title}
      </h4>
      <ul className="flex flex-wrap gap-2">
        {aliases.data.map((a) => (
          <li key={a.id} className="chip bg-white px-3 py-1 text-sm text-ink ring-1 ring-line">
            {a.alias}
            <span className="text-xs text-ink-subtle">({humanize(a.source)})</span>
            {a.status !== "approved" && <StatusBadge status={a.status} />}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Tag({ children }: { children: React.ReactNode }) {
  return <span className="chip bg-brand-50 px-2 py-0.5 text-xs text-brand-700">{children}</span>;
}
