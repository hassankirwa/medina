//! Stock adjustment calls: balances to pick a batch from, locations for a new lot,
//! posting an adjustment, the branch's adjustment postings, and reversals.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import type { AdjustmentBody, Balance } from "./stockAdjust";

export type Posting = Schemas["PostingDto"];
export type PostingSummary = Schemas["PostingSummaryDto"];
export type PostingPage = Schemas["PostingPage"];
export type Location = Schemas["LocationDto"];

/** Every balance of a SKU at a branch (a SKU has tens of batches, not thousands). */
export function useBranchSkuBalances(branchId: string | null, skuId: string | null) {
  return useQuery<Balance[], ApiError>({
    queryKey: ["stock", "balances", branchId, skuId],
    queryFn: async () => {
      const items: Balance[] = [];
      let after: string | undefined;
      for (let page = 0; page < 10; page++) {
        const res = await call(
          api.GET("/api/v1/branches/{branch_id}/stock/balances", {
            params: {
              path: { branch_id: branchId ?? "" },
              query: { sku_id: skuId ?? "", limit: 200, ...(after ? { after } : {}) },
            },
          }),
        );
        items.push(...res.items);
        if (!res.next_cursor) break;
        after = res.next_cursor;
      }
      return items;
    },
    enabled: !!branchId && !!skuId,
  });
}

export function useLocations(branchId: string | null, enabled: boolean) {
  return useQuery<Location[], ApiError>({
    queryKey: ["branches", branchId, "locations"],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/locations", {
          params: { path: { branch_id: branchId ?? "" } },
        }),
      ),
    enabled: enabled && !!branchId,
    staleTime: 60_000,
  });
}

export function usePostAdjustment() {
  const qc = useQueryClient();
  return useMutation<Posting, ApiError, { branchId: string; body: AdjustmentBody; key: string }>({
    mutationFn: ({ branchId, body, key }) =>
      call(
        api.POST("/api/v1/branches/{branch_id}/stock/adjustments", {
          params: { path: { branch_id: branchId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: (posting) => {
      qc.setQueryData(["stock", "posting", posting.id], posting);
      void qc.invalidateQueries({ queryKey: ["stock"] });
      void qc.invalidateQueries({ queryKey: ["search"] });
    },
  });
}

export function useAdjustmentPostings(branchId: string | null, limit = 20) {
  return useQuery<PostingPage, ApiError>({
    queryKey: ["stock", "postings", branchId, "adjustment", limit],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/stock/postings", {
          params: { path: { branch_id: branchId ?? "" }, query: { kind: "adjustment", limit } },
        }),
      ),
    enabled: !!branchId,
    placeholderData: keepPreviousData,
  });
}

export function usePosting(id: string) {
  return useQuery<Posting, ApiError>({
    queryKey: ["stock", "posting", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/stock/postings/{posting_id}", { params: { path: { posting_id: id } } }),
      ),
    staleTime: 60_000,
  });
}

export function useReversePosting() {
  const qc = useQueryClient();
  return useMutation<Posting, ApiError, { postingId: string; reason: string; key: string }>({
    mutationFn: ({ postingId, reason, key }) =>
      call(
        api.POST("/api/v1/stock/postings/{posting_id}/reverse", {
          params: { path: { posting_id: postingId }, header: { "Idempotency-Key": key } },
          body: { reason },
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["stock"] }),
  });
}
