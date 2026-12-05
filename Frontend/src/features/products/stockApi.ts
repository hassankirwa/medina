//! Products module phase 1 reads: the catalogue list with stock, the overview
//! cards, product profiles, stock by branch, reorder rules, movements and batches.

import {
  keepPreviousData,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type ProductListItem = Schemas["ProductListItemDto"];
export type ProductListPage = Schemas["ProductListPage"];
export type ProductSkuSummary = Schemas["ProductSkuDto"];
export type ProductsOverview = Schemas["ProductsOverviewDto"];
export type ProductStockStatus = Schemas["ProductStockStatusDto"];
export type StockStatus = Schemas["StockStatusDto"];
export type Schedule = Schemas["ScheduleDto"];
export type ProductCategory = Schemas["ProductCategoryDto"];
export type ProductProfile = Schemas["ProductProfileDto"];
export type SkuStockByBranch = Schemas["SkuStockByBranch"];
export type BranchStock = Schemas["BranchStockDto"];
export type BucketQuantities = Schemas["BucketQuantitiesDto"];
export type ReorderRule = Schemas["ReorderRuleDto"];
export type Movement = Schemas["MovementDto"];
export type MovementPage = Schemas["MovementPage"];
export type BatchStock = Schemas["BatchStockDto"];
export type BatchStockPage = Schemas["BatchStockPage"];
export type ExpiryWindow = Schemas["ExpiryWindowDto"];

export const stockKey = ["products-stock"] as const;

export interface ProductListFilter {
  status?: "draft" | "in_review" | "approved" | "inactive";
  q?: string;
  category_id?: string;
  schedule?: Schedule;
  stock_status?: ProductStockStatus;
  expiring?: boolean;
  branch_id?: string;
  limit?: number;
  after?: string;
}

export function useProductList(filter: ProductListFilter) {
  return useQuery<ProductListPage, ApiError>({
    queryKey: [...stockKey, "list", filter],
    queryFn: () => call(api.GET("/api/v1/products", { params: { query: filter } })),
    placeholderData: keepPreviousData,
  });
}

export function useProductsOverview(branchId?: string) {
  return useQuery<ProductsOverview, ApiError>({
    queryKey: [...stockKey, "overview", branchId ?? null],
    queryFn: () =>
      call(
        api.GET("/api/v1/products/overview", {
          params: { query: branchId ? { branch_id: branchId } : {} },
        }),
      ),
  });
}

export function useProductCategories() {
  return useQuery<ProductCategory[], ApiError>({
    queryKey: [...stockKey, "categories"],
    queryFn: async () => (await call(api.GET("/api/v1/product-categories"))).items,
    staleTime: 60_000,
  });
}

export function useProductProfile(productId: string) {
  return useQuery<ProductProfile, ApiError>({
    queryKey: [...stockKey, "profile", productId],
    queryFn: () =>
      call(
        api.GET("/api/v1/products/{product_id}/profile", {
          params: { path: { product_id: productId } },
        }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function skuStockQuery(skuId: string, enabled = true) {
  return {
    queryKey: [...stockKey, "sku", skuId],
    queryFn: () =>
      call<SkuStockByBranch>(
        api.GET("/api/v1/skus/{sku_id}/stock", { params: { path: { sku_id: skuId } } }),
      ),
    enabled,
  };
}

export function useSkuStock(skuId: string, enabled = true) {
  return useQuery<SkuStockByBranch, ApiError>(skuStockQuery(skuId, enabled));
}

export function useSkuMovements(skuId: string, enabled = true, limit = 10) {
  return useInfiniteQuery<MovementPage, ApiError>({
    queryKey: [...stockKey, "movements", skuId, limit],
    queryFn: ({ pageParam }) =>
      call(
        api.GET("/api/v1/skus/{sku_id}/movements", {
          params: {
            path: { sku_id: skuId },
            query: { limit, ...(pageParam ? { before: pageParam as string } : {}) },
          },
        }),
      ),
    initialPageParam: undefined,
    getNextPageParam: (last) => last.next_before ?? undefined,
    enabled,
  });
}

export interface BatchFilter {
  product_id?: string;
  sku_id?: string;
  branch_id?: string;
  expiry?: ExpiryWindow;
  limit?: number;
}

export function useStockBatches(filter: BatchFilter, enabled = true) {
  return useQuery<BatchStockPage, ApiError>({
    queryKey: [...stockKey, "batches", filter],
    queryFn: () => call(api.GET("/api/v1/stock/batches", { params: { query: filter } })),
    enabled,
  });
}

export function useSetReorderRule(skuId: string, branchId: string) {
  const qc = useQueryClient();
  return useMutation<ReorderRule, ApiError, { body: Schemas["ReorderRuleRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.PUT("/api/v1/skus/{sku_id}/reorder-rules/{branch_id}", {
          params: {
            path: { sku_id: skuId, branch_id: branchId },
            header: { "Idempotency-Key": key },
          },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: stockKey }),
  });
}

export function useRemoveReorderRule(skuId: string, branchId: string) {
  const qc = useQueryClient();
  return useMutation<unknown, ApiError, { expectedVersion: number; key: string }>({
    mutationFn: ({ expectedVersion, key }) =>
      call(
        api.DELETE("/api/v1/skus/{sku_id}/reorder-rules/{branch_id}", {
          params: {
            path: { sku_id: skuId, branch_id: branchId },
            query: { expected_version: expectedVersion },
            header: { "Idempotency-Key": key },
          },
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: stockKey }),
  });
}
