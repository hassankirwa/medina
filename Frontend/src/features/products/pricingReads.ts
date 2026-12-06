//! Pricing reads the products screens show (BD-04, BD-07, BD-42): a SKU's prices
//! in force and scheduled, its weighted-average cost, its price history and the
//! pricing settings in force. Writes (price change requests) live in pricingApi.ts,
//! whose query keys these share so an approved change refreshes these screens too.

import { useQuery } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { marginFlagged, roundDecimal, timesQuantity } from "./priceMath";
import {
  pricingKey,
  type PriceLevel,
  type PricingValues,
  type SkuCost,
  type SkuPrice,
  type SkuPricePage,
  type SkuPrices,
} from "./pricingApi";

export type {
  PriceLevel,
  PricingSettings,
  PricingValues,
  SaleUnit,
  SkuCost,
  SkuPrice,
  SkuPricePage,
  SkuPrices,
} from "./pricingApi";
export { usePricingSettings } from "./pricingApi";
export { LEVEL_LABEL, priceChangeNumber } from "./pricingLabels";
export type WholesalePrice = Schemas["WholesalePriceDto"];

/** Organization-wide prices (no branch): the same cache entry as pricingApi's useSkuPrices(id). */
export function skuPricesQuery(skuId: string, enabled = true) {
  return {
    queryKey: [...pricingKey, "sku", skuId, "prices", null],
    queryFn: () =>
      call<SkuPrices>(
        api.GET("/api/v1/skus/{sku_id}/prices", { params: { path: { sku_id: skuId } } }),
      ),
    enabled: enabled && !!skuId,
  };
}

export function useSkuPrices(skuId: string, enabled = true) {
  return useQuery<SkuPrices, ApiError>(skuPricesQuery(skuId, enabled));
}

export function useSkuCost(skuId: string, enabled = true) {
  return useQuery<SkuCost, ApiError>({
    queryKey: [...pricingKey, "sku", skuId, "cost"],
    queryFn: () =>
      call(api.GET("/api/v1/skus/{sku_id}/cost", { params: { path: { sku_id: skuId } } })),
    enabled: enabled && !!skuId,
  });
}

export function useSkuPriceHistory(skuId: string, enabled = true, limit = 10) {
  return useQuery<SkuPricePage, ApiError>({
    queryKey: [...pricingKey, "sku", skuId, "history", { limit }],
    queryFn: () =>
      call(
        api.GET("/api/v1/skus/{sku_id}/prices/history", {
          params: { path: { sku_id: skuId }, query: { limit } },
        }),
      ),
    enabled: enabled && !!skuId,
  });
}

/** "GRN-00205". */
export function receiptRef(n: number | null | undefined): string | null {
  return n == null ? null : `GRN-${String(n).padStart(5, "0")}`;
}

/**
 * The unit a SKU's costs are shown in: the unit of its wholesale price in force
 * with the most base units (the pack it is sold in), else its largest sale unit,
 * else the base unit itself.
 */
export function referenceUnit(prices: SkuPrices): { code: string; baseQuantity: number } {
  const wholesale = prices.in_force
    .filter((p) => p.level === "wholesale")
    .sort((a, b) => b.base_quantity - a.base_quantity)[0];
  if (wholesale) return { code: wholesale.unit_code, baseQuantity: wholesale.base_quantity };
  const unit = [...prices.units].sort((a, b) => b.base_quantity - a.base_quantity)[0];
  return unit
    ? { code: unit.unit_code, baseQuantity: unit.base_quantity }
    : { code: "", baseQuantity: 1 };
}

/** A per-base-unit cost (6 places) for `baseQuantity` base units, in cents. */
export function costFor(perBase: string | null | undefined, baseQuantity: number): string | null {
  return roundDecimal(timesQuantity(perBase, baseQuantity), 2);
}

/** Prices in force, wholesale first, then by unit from the largest. */
export function sortPrices(prices: SkuPrice[]): SkuPrice[] {
  const rank = (l: PriceLevel) => (l === "wholesale" ? 0 : 1);
  return [...prices].sort(
    (a, b) =>
      rank(a.level) - rank(b.level) ||
      b.base_quantity - a.base_quantity ||
      a.effective_from.localeCompare(b.effective_from),
  );
}

/** The wholesale price in force for the reference unit. */
export function headlineWholesale(prices: SkuPrices): SkuPrice | null {
  const unit = referenceUnit(prices);
  return (
    prices.in_force.find((p) => p.level === "wholesale" && p.unit_code === unit.code) ??
    prices.in_force.find((p) => p.level === "wholesale") ??
    null
  );
}

/** A margin under the settings' flag threshold (never refused, only shown). */
export function isFlagged(
  margin: string | null | undefined,
  settings: PricingValues | null | undefined,
): boolean {
  return !!settings && marginFlagged(margin, settings.margin_flag_below);
}
