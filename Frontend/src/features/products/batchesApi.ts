//! Batch, overview and per-branch stock reads for the Batches & expiry screen and
//! the mobile lookup. Read-only: nothing here changes stock.

import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { api, call, type ApiError, type Branch, type Me, type Schemas } from "../../api/client";
import type { BatchRow, Bucket, ExpiryWindow } from "./batches";

export type BatchPage = Schemas["BatchStockPage"];
export type ProductsOverview = Schemas["ProductsOverviewDto"];
export type SkuStockByBranch = Schemas["SkuStockByBranch"];

/** Branches where the user holds every one of `perms` (organization permissions count too). */
export function branchesWith(me: Me, perms: string[]): Branch[] {
  const org = new Set(me.organization_permissions);
  return me.branches
    .filter((b) => perms.every((p) => org.has(p) || b.permissions.includes(p)))
    .map((b) => b.branch);
}

/** What the batch screens may show: stock by branch, and lots with their expiry. */
export function batchAccess(me: Me) {
  const stockBranches = branchesWith(me, ["inventory.stock.read"]);
  const batchBranches = branchesWith(me, ["inventory.stock.read", "inventory.batch.read"]);
  return {
    stockBranches,
    batchBranches,
    stock: stockBranches.length > 0,
    batches: batchBranches.length > 0,
  };
}

export interface BatchFilter {
  branch_id?: string;
  product_id?: string;
  sku_id?: string;
  expiry?: ExpiryWindow;
  bucket?: Bucket;
  limit?: number;
}

function fetchBatches(filter: BatchFilter, after?: string) {
  return call<BatchPage>(
    api.GET("/api/v1/stock/batches", {
      params: { query: { limit: 50, ...filter, ...(after ? { after } : {}) } },
    }),
  );
}

/** The batch table: a page at a time, "Show more" asks for the next. */
export function useBatchPages(filter: BatchFilter, enabled = true) {
  return useInfiniteQuery<BatchPage, ApiError>({
    queryKey: ["stock", "batches", "pages", filter],
    queryFn: ({ pageParam }) => fetchBatches(filter, pageParam as string | undefined),
    initialPageParam: undefined,
    getNextPageParam: (last) => last.next_cursor ?? undefined,
    placeholderData: keepPreviousData,
    enabled,
  });
}

/**
 * Every batch expiring before `until` (`YYYY-MM-DD`), for the expiry chart. The
 * API returns soonest expiry first, so paging stops at the first row past it.
 */
export async function fetchBatchesUntil(
  filter: Omit<BatchFilter, "expiry" | "bucket">,
  until: string,
  maxPages = 20,
): Promise<{ rows: BatchRow[]; complete: boolean }> {
  const rows: BatchRow[] = [];
  let after: string | undefined;
  for (let i = 0; i < maxPages; i++) {
    const page = await fetchBatches({ ...filter, limit: 200 }, after);
    for (const r of page.items) {
      if (r.expires_on >= until) return { rows, complete: true };
      rows.push(r);
    }
    if (!page.next_cursor) return { rows, complete: true };
    after = page.next_cursor;
  }
  return { rows, complete: false };
}

export function useBatchesUntil(
  filter: Omit<BatchFilter, "expiry" | "bucket">,
  until: string,
  enabled = true,
) {
  return useQuery<{ rows: BatchRow[]; complete: boolean }, ApiError>({
    queryKey: ["stock", "batches", "until", filter, until],
    queryFn: () => fetchBatchesUntil(filter, until),
    enabled,
    staleTime: 30_000,
  });
}

export function useProductsOverview(branchId: string | undefined) {
  return useQuery<ProductsOverview, ApiError>({
    queryKey: ["products", "overview", branchId ?? null],
    queryFn: () =>
      call(
        api.GET("/api/v1/products/overview", {
          params: { query: branchId ? { branch_id: branchId } : {} },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useSkuStock(skuId: string | null, enabled = true) {
  return useQuery<SkuStockByBranch, ApiError>({
    queryKey: ["stock", "sku", skuId],
    queryFn: () =>
      call(api.GET("/api/v1/skus/{sku_id}/stock", { params: { path: { sku_id: skuId ?? "" } } })),
    enabled: enabled && !!skuId,
  });
}

/** Sellable batches of one SKU, soonest expiry first (for "pick first"). */
export function useSkuBatches(skuId: string | null, enabled = true) {
  return useQuery<BatchPage, ApiError>({
    queryKey: ["stock", "batches", "sku", skuId],
    queryFn: () => fetchBatches({ sku_id: skuId ?? "", bucket: "available", limit: 50 }),
    enabled: enabled && !!skuId,
  });
}
