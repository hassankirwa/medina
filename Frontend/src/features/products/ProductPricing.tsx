//! Pricing on the product detail screen (design 2): the wholesale price card,
//! the pricing panel (last receipt cost with its goods receipt, weighted-average
//! cost, wholesale and retail per unit, markup and margin), the Pricing tab
//! (prices in force, scheduled and their history) and the receipt costs shown
//! under Suppliers. Cost, markup and margin need `pricing.manage` or
//! `pricing.approve` (BD-43); everyone with price access sees the prices.
//! Branch pricing (BD-44): the transfer price (main cost + transfer markup) and what
//! each site sells at, from its own branch price or the organization list.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import type { ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "./access";
import type { Sku } from "./api";
import { formatKes, formatPercent } from "./priceMath";
import {
  LEVEL_LABEL,
  costFor,
  headlineWholesale,
  isFlagged,
  priceChangeNumber,
  receiptRef,
  referenceUnit,
  sortPrices,
  useSkuPriceHistory,
  useSkuPrices,
  type SkuPrice,
  type SkuPrices,
} from "./pricingReads";
import { useBranchPrices, type SitePrices } from "./pricingApi";
import { transferCost } from "./pricingMath";
import { MarginText } from "./pricingParts";
import { Loading } from "./ProductsShell";
import { formatDate } from "./stockLabels";

function Kv({ k, v, sub }: { k: ReactNode; v: ReactNode; sub?: ReactNode }) {
  return (
    <div className="flex justify-between gap-3 border-b border-line/60 py-1.5 last:border-0">
      <dt className="min-w-0 text-ink-muted">{k}</dt>
      <dd className="text-right font-semibold text-ink">
        <span className="whitespace-nowrap">{v ?? "—"}</span>
        {sub && <span className="block text-xs font-normal text-ink-subtle">{sub}</span>}
      </dd>
    </div>
  );
}

function Muted({ children }: { children: ReactNode }) {
  return <p className="text-sm text-ink-subtle">{children}</p>;
}

/** Markup and margin of one price, with its checks, for cost readers. */
function Checks({ price, prices }: { price: SkuPrice; prices: SkuPrices }) {
  const f = price.figures;
  if (!f) return null;
  if (f.unit_cost == null) return <>no cost yet</>;
  const flagged = f.margin_flagged ?? isFlagged(f.margin_percent, prices.settings);
  return (
    <>
      markup {formatPercent(f.markup_percent)} · margin{" "}
      <MarginText margin={f.margin_percent} flagged={flagged} className="text-xs" />
      {f.below_minimum && (
        <span className="chip ml-1 bg-danger-50 px-1.5 py-0 text-[0.65rem] text-danger">
          under minimum {formatKes(f.minimum_price)}
        </span>
      )}
    </>
  );
}

// ------------------------------------------------------------- summary card

/** The "Wholesale price" card: the first SKU's headline wholesale price. */
export function WholesaleCard({ skus, skusPending }: { skus: Sku[]; skusPending: boolean }) {
  const access = useCatalogueAccess();
  const first = skus[0];
  const prices = useSkuPrices(first?.id ?? "", access.prices && !!first);
  const note = (t: ReactNode) => <p className="text-xs text-ink-subtle">{t}</p>;
  const value = (t: ReactNode, tone?: string) => (
    <p className={clsx("text-2xl font-extrabold text-ink", tone)}>{t}</p>
  );
  if (!access.prices) return note("Needs pricing access");
  if (skusPending) return value("…");
  if (!first) return note("No approved SKU yet: it can't be priced.");
  if (prices.isPending) return value("…");
  if (prices.error) return <ErrorNotice error={prices.error} />;
  const w = headlineWholesale(prices.data);
  if (!w) return note("No wholesale price yet. Prices are set by a price change request.");
  const f = w.figures;
  const flagged = f?.margin_flagged ?? isFlagged(f?.margin_percent, prices.data.settings);
  return (
    <>
      {value(
        <>
          {formatKes(w.price)} <span className="text-base font-bold">/ {w.unit_code}</span>
        </>,
      )}
      {access.cost && f?.unit_cost != null
        ? note(
            <>
              <MarginText margin={f.margin_percent} flagged={flagged} className="text-xs" /> margin
              on cost {formatKes(f.unit_cost)}
            </>,
          )
        : note(
            access.cost
              ? "No cost yet: margin shows after a costed receipt"
              : `per ${w.unit_code} · excl. VAT`,
          )}
    </>
  );
}

// ------------------------------------------------------------ pricing panel

/** The side panel: costs and prices of each approved SKU. */
export function PricingPanelBody({ productId, skus }: { productId: string; skus: Sku[] }) {
  const access = useCatalogueAccess();
  if (!access.prices)
    return <Muted>Prices show to finance, approvers and those who quote prices.</Muted>;
  if (skus.length === 0) return <Muted>No approved SKU, so no prices.</Muted>;
  return (
    <div className="flex flex-col gap-4">
      {skus.map((s) => (
        <SkuPricing key={s.id} sku={s} titled={skus.length > 1} />
      ))}
      <p className="text-xs text-ink-subtle">
        Prices exclude VAT.
        {access.cost && " Costs are weighted-average landed cost per unit, excl. VAT."}{" "}
        <Link
          to="/products/p/$productId"
          params={{ productId }}
          search={{ tab: "pricing" }}
          replace
          className="link"
        >
          Price history →
        </Link>
      </p>
    </div>
  );
}

function SkuPricing({ sku, titled }: { sku: Sku; titled: boolean }) {
  const access = useCatalogueAccess();
  const prices = useSkuPrices(sku.id);
  return (
    <div>
      {titled && (
        <p className="mb-1.5 text-sm font-semibold text-ink">
          {sku.stock_code} · {sku.presentation}
        </p>
      )}
      {prices.isPending ? (
        <p className="text-sm">…</p>
      ) : prices.error ? (
        <ErrorNotice error={prices.error} />
      ) : (
        <>
          <dl className="text-sm">
            {access.cost && <CostRows prices={prices.data} />}
            {sortPrices(prices.data.in_force).map((p) => (
              <Kv
                key={p.id}
                k={`${LEVEL_LABEL[p.level]} (per ${p.unit_code})`}
                v={formatKes(p.price)}
                sub={access.cost ? <Checks price={p} prices={prices.data} /> : undefined}
              />
            ))}
            {prices.data.in_force.length === 0 && (
              <Kv k="Prices" v={<span className="font-normal text-ink-subtle">None yet</span>} />
            )}
            {sortPrices(prices.data.scheduled).map((p) => (
              <Kv
                key={p.id}
                k={`${LEVEL_LABEL[p.level]} (per ${p.unit_code}) from ${formatDate(p.effective_from)}`}
                v={formatKes(p.price)}
                sub="scheduled"
              />
            ))}
            <Kv
              k="Agent discount limit"
              v={
                <span className="font-normal whitespace-normal text-ink-subtle">
                  Arrives with Customers / Sales
                </span>
              }
            />
          </dl>
          {access.cost && !prices.data.settings && (
            <p className="mt-2 rounded-control bg-warning-50 px-3 py-2 text-xs font-semibold text-warning">
              Pricing settings aren&apos;t approved yet, so minimum markups and margin flags
              aren&apos;t checked.
            </p>
          )}
        </>
      )}
    </div>
  );
}

function ReceiptRef({ prices }: { prices: SkuPrices }) {
  const me = useCurrentMe();
  const c = prices.cost;
  const ref = receiptRef(c?.last_goods_receipt_number);
  if (!c || !ref) return null;
  const canOpen =
    !!c.last_goods_receipt_id && me.organization_permissions.includes("procurement.po.read");
  return canOpen ? (
    <Link
      to="/procurement/receipts/$receiptId"
      params={{ receiptId: c.last_goods_receipt_id! }}
      className="link"
    >
      {ref}
    </Link>
  ) : (
    <>{ref}</>
  );
}

function CostRows({ prices }: { prices: SkuPrices }) {
  const c = prices.cost;
  const unit = referenceUnit(prices);
  const per = unit.code ? `per ${unit.code}` : "";
  return (
    <>
      <Kv
        k={
          <>
            Last receipt cost
            {c?.last_goods_receipt_number != null && (
              <>
                {" "}
                (<ReceiptRef prices={prices} />)
              </>
            )}
          </>
        }
        v={
          c?.last_receipt_cost ? (
            formatKes(costFor(c.last_receipt_cost, unit.baseQuantity))
          ) : (
            <span className="font-normal text-ink-subtle">No costed receipt yet</span>
          )
        }
        sub={
          c?.last_receipt_cost
            ? [per, c.last_received_on && `received ${formatDate(c.last_received_on)}`]
                .filter(Boolean)
                .join(" · ")
            : undefined
        }
      />
      <Kv
        k="Weighted-average cost"
        v={
          c?.average_cost ? (
            formatKes(costFor(c.average_cost, unit.baseQuantity))
          ) : (
            <span className="font-normal text-ink-subtle">No cost yet</span>
          )
        }
        sub={c?.average_cost ? per : undefined}
      />
      {prices.settings && (
        <Kv
          k="Transfer price to branches"
          v={
            c?.average_cost ? (
              formatKes(costFor(transferCost(c.average_cost, prices.settings), unit.baseQuantity))
            ) : (
              <span className="font-normal text-ink-subtle">No cost yet</span>
            )
          }
          sub={`main cost + ${formatPercent(prices.settings.min_markup_main_to_branch)} · calculated`}
        />
      )}
    </>
  );
}

// -------------------------------------------------------------- pricing tab

/** The Pricing tab: per SKU, prices in force and scheduled with their checks, and history. */
export function PricingTabBody({ skus }: { skus: Sku[] }) {
  const access = useCatalogueAccess();
  if (!access.prices)
    return (
      <Muted>
        Prices show to finance, approvers and those who quote prices. Ask an administrator for
        pricing access.
      </Muted>
    );
  if (skus.length === 0) return <Muted>No approved SKU, so no prices.</Muted>;
  return (
    <div className="flex flex-col gap-6">
      {skus.map((s) => (
        <SkuPriceTables key={s.id} sku={s} titled={skus.length > 1} />
      ))}
    </div>
  );
}

const tableBox = "overflow-x-auto rounded-control border border-line bg-white/80";
const thead = "bg-brand-50/70 text-xs font-semibold text-ink-muted";
const th = "border-b border-line px-3 py-2.5 whitespace-nowrap text-left";
const thR = "border-b border-line px-3 py-2.5 whitespace-nowrap text-right";
const td = "px-3 py-2.5 whitespace-nowrap";
const tdR = "px-3 py-2.5 whitespace-nowrap text-right";

function SkuPriceTables({ sku, titled }: { sku: Sku; titled: boolean }) {
  const access = useCatalogueAccess();
  const prices = useSkuPrices(sku.id);
  const history = useSkuPriceHistory(sku.id, true, 10);
  if (prices.isPending) return <Loading label="Loading prices…" />;
  if (prices.error) return <ErrorNotice error={prices.error} />;
  const p = prices.data;
  const rows = [
    ...sortPrices(p.in_force).map((x) => ({ x, scheduled: false })),
    ...sortPrices(p.scheduled).map((x) => ({ x, scheduled: true })),
  ];
  return (
    <section aria-label={`Prices of ${sku.stock_code}`} className="flex flex-col gap-3">
      {titled && (
        <h3 className="font-bold text-ink">
          {sku.stock_code} · {sku.presentation}
        </h3>
      )}
      {rows.length === 0 ? (
        <Muted>No price yet. Prices are set by a price change request, approved by finance.</Muted>
      ) : (
        <div className={tableBox}>
          <table
            className={clsx(
              "w-full border-collapse text-sm",
              access.cost ? "min-w-[52rem]" : "min-w-[30rem]",
            )}
          >
            <caption className="sr-only">
              Prices of {sku.stock_code}, as of {p.as_of}
            </caption>
            <thead className={thead}>
              <tr>
                <th className={th}>Level</th>
                <th className={th}>Unit</th>
                <th className={thR}>Price</th>
                {access.cost && (
                  <>
                    <th className={thR}>Unit cost</th>
                    <th className={thR}>Markup</th>
                    <th className={thR}>Margin</th>
                    <th className={thR}>Minimum</th>
                  </>
                )}
                <th className={th}>From</th>
                <th className={th}>Request</th>
              </tr>
            </thead>
            <tbody>
              {rows.map(({ x, scheduled }) => {
                const f = x.figures;
                return (
                  <tr key={x.id} className="border-b border-line/70 last:border-0">
                    <td className={td}>
                      {LEVEL_LABEL[x.level]}
                      {scheduled && (
                        <span className="chip ml-1.5 bg-info-50 px-2 py-0 text-xs text-brand-700">
                          Scheduled
                        </span>
                      )}
                    </td>
                    <td className={td}>
                      {x.unit_code}{" "}
                      <span className="text-xs text-ink-subtle">
                        ({x.base_quantity} {sku.base_unit})
                      </span>
                    </td>
                    <td className={clsx(tdR, "font-bold text-ink")}>{formatKes(x.price)}</td>
                    {access.cost && (
                      <>
                        <td className={tdR}>{f?.unit_cost ? formatKes(f.unit_cost) : "—"}</td>
                        <td className={tdR}>{formatPercent(f?.markup_percent)}</td>
                        <td className={tdR}>
                          <MarginText
                            margin={f?.margin_percent}
                            flagged={f?.margin_flagged ?? isFlagged(f?.margin_percent, p.settings)}
                          />
                        </td>
                        <td className={clsx(tdR, f?.below_minimum && "font-semibold text-danger")}>
                          {f?.minimum_price ? formatKes(f.minimum_price) : "—"}
                          {f?.below_minimum && (
                            <span className="block text-xs">price under it</span>
                          )}
                        </td>
                      </>
                    )}
                    <td className={td}>{formatDate(x.effective_from)}</td>
                    <td className={clsx(td, "font-mono text-xs")}>
                      {priceChangeNumber(x.price_change_number)}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {access.cost && p.settings && (
        <p className="text-xs text-ink-subtle">
          Minimum is the branch cost (cost plus {p.settings.min_markup_main_to_branch}% transfer
          markup) plus {p.settings.min_markup_branch_selling}% {p.settings.markup_basis}; margins
          under {p.settings.margin_flag_below}% are flagged. Prices exclude VAT.
        </p>
      )}

      <BranchPriceTable sku={sku} />

      <h4 className="mt-1 text-sm font-bold text-ink">Price history</h4>
      {history.isPending ? (
        <p className="text-sm">…</p>
      ) : history.error ? (
        <ErrorNotice error={history.error} />
      ) : history.data.items.length === 0 ? (
        <Muted>No approved price yet.</Muted>
      ) : (
        <ul aria-label={`Price history of ${sku.stock_code}`} className="divide-y divide-line">
          {history.data.items.map((h) => (
            <li key={h.id} className="flex flex-wrap items-baseline justify-between gap-2 py-2">
              <span className="text-sm">
                <b className="text-ink">{formatKes(h.price)}</b>{" "}
                {LEVEL_LABEL[h.level].toLowerCase()} per {h.unit_code} from{" "}
                {formatDate(h.effective_from)}
              </span>
              <span className="text-xs text-ink-subtle">
                {priceChangeNumber(h.price_change_number)} · approved by {h.approved_by_name}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- suppliers

/** Under Suppliers: the latest receipt and its landed cost, for cost readers. */
export function SupplierCostsBody({ skus }: { skus: Sku[] }) {
  const access = useCatalogueAccess();
  return (
    <div className="flex flex-col gap-3">
      {access.cost && skus.map((s) => <LastReceipt key={s.id} sku={s} titled={skus.length > 1} />)}
      <p className="text-sm text-ink-subtle">
        Main and alternative suppliers per product aren&apos;t recorded yet. Purchase orders and
        goods receipts are under Procurement.
      </p>
    </div>
  );
}

function LastReceipt({ sku, titled }: { sku: Sku; titled: boolean }) {
  const prices = useSkuPrices(sku.id);
  if (prices.isPending) return <p className="text-sm">…</p>;
  if (prices.error) return <ErrorNotice error={prices.error} />;
  return (
    <div>
      {titled && (
        <p className="mb-1 text-sm font-semibold text-ink">
          {sku.stock_code} · {sku.presentation}
        </p>
      )}
      <dl className="text-sm">
        <CostRows prices={prices.data} />
      </dl>
    </div>
  );
}

// --------------------------------------------------------- prices by branch

/** What each site sells the SKU at today: its own branch price, else the organization's. */
function BranchPriceTable({ sku }: { sku: Sku }) {
  const access = useCatalogueAccess();
  const sites = useBranchPrices(sku.id);
  const rows = (sites.data?.sites ?? []).flatMap((s: SitePrices) =>
    sortPrices(s.prices).map((x) => ({ site: s, x })),
  );
  return (
    <>
      <h4 className="mt-1 text-sm font-bold text-ink">Prices by branch</h4>
      {sites.isPending ? (
        <p className="text-sm">…</p>
      ) : sites.error ? (
        <ErrorNotice error={sites.error} />
      ) : rows.length === 0 ? (
        <Muted>No site sells it yet: no approved price.</Muted>
      ) : (
        <div className={tableBox}>
          <table
            className={clsx(
              "w-full border-collapse text-sm",
              access.cost ? "min-w-[52rem]" : "min-w-[30rem]",
            )}
          >
            <caption className="sr-only">Prices of {sku.stock_code} by branch</caption>
            <thead className={thead}>
              <tr>
                <th className={th}>Branch</th>
                <th className={th}>Price</th>
                <th className={thR}>Sells at</th>
                <th className={th}>Source</th>
                {access.cost && (
                  <>
                    <th className={thR}>Cost</th>
                    <th className={thR}>Minimum</th>
                    <th className={thR}>Margin</th>
                  </>
                )}
              </tr>
            </thead>
            <tbody>
              {rows.map(({ site, x }) => {
                const f = x.figures;
                const main = site.branch.is_main_warehouse;
                return (
                  <tr
                    key={`${site.branch.branch_id}-${x.id}`}
                    className="border-b border-line/70 last:border-0"
                  >
                    <td className={td}>
                      {site.branch.name}{" "}
                      <span className="text-xs text-ink-subtle">({site.branch.code})</span>
                    </td>
                    <td className={td}>
                      {LEVEL_LABEL[x.level]} per {x.unit_code}
                    </td>
                    <td className={clsx(tdR, "font-bold text-ink")}>{formatKes(x.price)}</td>
                    <td className={td}>
                      <span
                        className={clsx(
                          "chip px-2 py-0 text-xs",
                          x.source === "branch"
                            ? "bg-brand-600 text-white"
                            : "bg-brand-50 text-brand-700",
                        )}
                      >
                        {x.source === "branch" ? "Branch price" : "Organization list"}
                      </span>
                    </td>
                    {access.cost && (
                      <>
                        <td className={tdR}>
                          {formatKes(main ? f?.unit_cost : f?.branch_cost)}
                          <span className="block text-xs text-ink-subtle">
                            {main ? "main cost" : "transfer price"}
                          </span>
                        </td>
                        <td className={clsx(tdR, f?.below_minimum && "font-semibold text-danger")}>
                          {f?.minimum_price ? formatKes(f.minimum_price) : "—"}
                          {f?.below_minimum && (
                            <span className="block text-xs">price under it</span>
                          )}
                        </td>
                        <td className={tdR}>
                          <MarginText
                            margin={f?.margin_percent}
                            flagged={f?.margin_flagged ?? false}
                          />
                        </td>
                      </>
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}
