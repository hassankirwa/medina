//! Product availability panel (design X2): beside the order lines, for the line in focus. What
//! this customer pays and why; at the selling branch what is free to sell and what other orders
//! hold; other branches for information only (never reservable from here, BD-27). Quantities
//! show in the line's unit, whole units only. No cost for sales roles (BD-43).

import { Info } from "lucide-react";
import { useCustomerPrices } from "../customers/agreementsApi";
import { formatKes } from "../products/priceMath";
import { useSkuStock } from "../products/stockApi";
import { Spinner } from "../../components/Spinner";

export function AvailabilityPanel({
  customerId,
  siteId,
  skuId,
  skuLabel,
  unitCode,
}: {
  customerId: string | null;
  siteId: string;
  skuId: string | null;
  skuLabel?: string;
  unitCode?: string;
}) {
  return (
    <aside
      aria-labelledby="x2-heading"
      className="glass flex flex-col gap-3 px-5 py-5 text-sm"
      data-testid="availability-panel"
    >
      <h2 id="x2-heading" className="text-lg font-bold">
        Availability
      </h2>
      {skuId ? (
        <Body
          customerId={customerId}
          siteId={siteId}
          skuId={skuId}
          skuLabel={skuLabel ?? ""}
          unitCode={unitCode ?? ""}
        />
      ) : (
        <p className="text-ink-subtle">Choose a line to see its stock and price here.</p>
      )}
    </aside>
  );
}

function Body({
  customerId,
  siteId,
  skuId,
  skuLabel,
  unitCode,
}: {
  customerId: string | null;
  siteId: string;
  skuId: string;
  skuLabel: string;
  unitCode: string;
}) {
  const prices = useCustomerPrices(customerId ?? "", customerId ? skuId : null, siteId);
  const stock = useSkuStock(skuId);
  const unit = prices.data?.units.find((u) => u.unit_code === unitCode);
  const per = unit?.base_quantity ?? 1;
  const inUnit = (base: number) => `${Math.floor(base / per)} ${unitCode || "units"}`;
  const here = stock.data?.branches.find((b) => b.branch_id === siteId);
  const others = stock.data?.branches.filter((b) => b.branch_id !== siteId) ?? [];
  return (
    <>
      <p className="font-semibold">{skuLabel}</p>
      {customerId && (
        <div className="rounded-control bg-brand-50/60 px-3 py-2">
          <p className="text-xs font-semibold text-ink-subtle">This customer pays</p>
          {prices.isPending ? (
            <Spinner className="size-4" />
          ) : unit?.price ? (
            <p>
              <span className="font-bold">{formatKes(unit.price)}</span> / {unitCode} ·{" "}
              {unit.source_label}
            </p>
          ) : (
            <p className="font-semibold text-danger">
              No price at this customer&apos;s level: the unit can&apos;t be ordered.
            </p>
          )}
        </div>
      )}
      {stock.isPending ? (
        <p role="status" className="flex items-center gap-2">
          <Spinner className="size-4" /> Loading stock…
        </p>
      ) : stock.error ? (
        <p className="text-ink-subtle">Stock isn&apos;t visible to you here.</p>
      ) : (
        <>
          <div>
            <p className="text-xs font-semibold tracking-wide text-ink-subtle uppercase">
              Here · {here?.branch_name ?? "selling branch"}
            </p>
            <dl className="mt-1 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1">
              <dt>Available to sell</dt>
              <dd className="font-bold tabular-nums" data-testid="x2-available">
                {inUnit(here?.quantities.available_to_promise ?? 0)}
              </dd>
              <dt>Reserved for other orders</dt>
              <dd className="tabular-nums">{inUnit(here?.quantities.reserved ?? 0)}</dd>
            </dl>
          </div>
          {others.length > 0 && (
            <div>
              <p className="text-xs font-semibold tracking-wide text-ink-subtle uppercase">
                Other branches · information only
              </p>
              <dl className="mt-1 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1">
                {others.map((b) => (
                  <div key={b.branch_id} className="contents">
                    <dt>{b.branch_name}</dt>
                    <dd className="tabular-nums">{inUnit(b.quantities.available_to_promise)}</dd>
                  </div>
                ))}
              </dl>
              <p className="mt-1 text-xs text-ink-subtle">Can&apos;t be reserved from here.</p>
            </div>
          )}
          <p className="flex items-start gap-1.5 text-xs text-ink-subtle">
            <Info aria-hidden className="mt-0.5 size-3.5 shrink-0" />
            Incoming transfers and purchase orders show here once warehouse and dispatch are built.
          </p>
        </>
      )}
    </>
  );
}
