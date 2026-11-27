//! Catalogue, search and stock calls for the Products module.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type Collection = Schemas["Collection"];
export type CatalogueRecord = Schemas["CatalogueRecordDto"];
export type CataloguePage = Schemas["CataloguePage"];
export type RecordStatus = Schemas["ReviewStateDto"]["status"];
export type ReviewStep = Schemas["ReviewStep"];
export type DraftBody = Schemas["DraftRequest"];
export type ReplaceBody = Schemas["ReplaceDraftRequest"];
export type DuplicateFlag = Schemas["DuplicateFlagDto"];
export type SearchResults = Schemas["SearchResultsDto"];
export type SearchHit = Schemas["SearchHitDto"];
export type Balance = Schemas["BalanceDto"];
export type AuditEvent = Schemas["AuditEventDto"];

export type Ingredient = Extract<CatalogueRecord, { entity: "ingredient" }>;
export type Manufacturer = Extract<CatalogueRecord, { entity: "manufacturer" }>;
export type Brand = Extract<CatalogueRecord, { entity: "brand" }>;
export type Formulation = Extract<CatalogueRecord, { entity: "formulation" }>;
export type Product = Extract<CatalogueRecord, { entity: "product" }>;
export type Sku = Extract<CatalogueRecord, { entity: "sku" }>;
export type SkuUom = Extract<CatalogueRecord, { entity: "sku_uom" }>;
export type Barcode = Extract<CatalogueRecord, { entity: "barcode" }>;
export type Alias = Extract<CatalogueRecord, { entity: "alias" }>;

export interface ListFilter {
  status?: RecordStatus;
  parent_id?: string;
  /** Typed text: records with a word starting with it (server-side). */
  q?: string;
  limit?: number;
  after?: string;
}

export const catalogueKey = ["catalogue"] as const;

export function fetchList(collection: Collection, filter: ListFilter = {}) {
  return call<CataloguePage>(
    api.GET("/api/v1/catalogue/{collection}", {
      params: { path: { collection }, query: { limit: 50, ...filter } },
    }),
  );
}

/** Every page of a collection (catalogue reference lists are small: hundreds, not millions). */
export async function fetchAll(collection: Collection, filter: ListFilter = {}) {
  const items: CatalogueRecord[] = [];
  let after: string | undefined;
  for (let page = 0; page < 20; page++) {
    const res = await fetchList(collection, { ...filter, limit: 200, after });
    items.push(...res.items);
    if (!res.next_cursor) break;
    after = res.next_cursor;
  }
  return items;
}

export function useCatalogueList(collection: Collection, filter: ListFilter, enabled = true) {
  return useQuery<CataloguePage, ApiError>({
    queryKey: [...catalogueKey, "list", collection, filter],
    queryFn: () => fetchList(collection, filter),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function useAllRecords<T extends CatalogueRecord = CatalogueRecord>(
  collection: Collection,
  filter: ListFilter = {},
  enabled = true,
) {
  return useQuery<T[], ApiError>({
    queryKey: [...catalogueKey, "all", collection, filter],
    queryFn: () => fetchAll(collection, filter) as Promise<T[]>,
    enabled,
    staleTime: 30_000,
  });
}

export function useRecord<T extends CatalogueRecord = CatalogueRecord>(
  collection: Collection,
  id: string | null | undefined,
) {
  return useQuery<T, ApiError>({
    queryKey: [...catalogueKey, "record", collection, id],
    queryFn: () =>
      call(
        api.GET("/api/v1/catalogue/{collection}/{id}", {
          params: { path: { collection, id: id ?? "" } },
        }),
      ) as Promise<T>,
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useCreateRecord(collection: Collection) {
  const qc = useQueryClient();
  return useMutation<CatalogueRecord, ApiError, { body: DraftBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/catalogue/{collection}", {
          params: { path: { collection }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: catalogueKey }),
  });
}

export function useReplaceDraft(collection: Collection, id: string) {
  const qc = useQueryClient();
  return useMutation<CatalogueRecord, ApiError, ReplaceBody>({
    mutationFn: (body) =>
      call(
        api.PUT("/api/v1/catalogue/{collection}/{id}", {
          params: { path: { collection, id } },
          body,
        }),
      ),
    onSuccess: (record) => {
      qc.setQueryData([...catalogueKey, "record", collection, id], record);
      void qc.invalidateQueries({ queryKey: catalogueKey });
    },
  });
}

export function useReviewStep(collection: Collection, id: string) {
  const qc = useQueryClient();
  return useMutation<
    CatalogueRecord,
    ApiError,
    { step: ReviewStep; comment?: string; key: string }
  >({
    mutationFn: ({ step, comment, key }) =>
      call(
        api.POST("/api/v1/catalogue/{collection}/{id}/{step}", {
          params: { path: { collection, id, step }, header: { "Idempotency-Key": key } },
          body: { comment: comment || null },
        }),
      ),
    onSuccess: (record) => {
      qc.setQueryData([...catalogueKey, "record", collection, id], record);
      void qc.invalidateQueries({ queryKey: catalogueKey });
      void qc.invalidateQueries({ queryKey: ["search"] });
    },
  });
}

export function useDuplicateFlags(collection: Collection, id: string, enabled: boolean) {
  return useQuery<DuplicateFlag[], ApiError>({
    queryKey: [...catalogueKey, "flags", collection, id],
    queryFn: () =>
      call(
        api.GET("/api/v1/catalogue/{collection}/{id}/duplicate-flags", {
          params: { path: { collection, id } },
        }),
      ),
    enabled,
  });
}

export function useResolveFlag() {
  const qc = useQueryClient();
  return useMutation<
    DuplicateFlag,
    ApiError,
    { flag: DuplicateFlag; resolution: "duplicate" | "not_duplicate"; note?: string }
  >({
    mutationFn: ({ flag, resolution, note }) =>
      call(
        api.POST("/api/v1/catalogue/duplicate-flags/{flag_id}/resolve", {
          params: { path: { flag_id: flag.id } },
          body: { expected_version: flag.version, resolution, note: note || null },
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: catalogueKey }),
  });
}

export function useProductSearch(q: string, branchId: string | null) {
  const term = q.trim();
  return useQuery<SearchResults, ApiError>({
    queryKey: ["search", term, branchId],
    queryFn: () =>
      call(
        api.GET("/api/v1/catalogue/search", {
          params: { query: { q: term, limit: 50, ...(branchId ? { branch_id: branchId } : {}) } },
        }),
      ),
    enabled: searchable(term),
    placeholderData: keepPreviousData,
  });
}

/** The API needs at least two letters or digits. */
export function searchable(q: string): boolean {
  return (q.match(/[\p{L}\p{N}]/gu)?.length ?? 0) >= 2;
}

export function useSkuBalances(branchId: string | null, skuId: string, enabled: boolean) {
  return useQuery<Balance[], ApiError>({
    queryKey: ["stock", "balances", branchId, skuId],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/branches/{branch_id}/stock/balances", {
            params: { path: { branch_id: branchId ?? "" }, query: { sku_id: skuId, limit: 200 } },
          }),
        )
      ).items,
    enabled: enabled && !!branchId,
  });
}

export function useAuditTrail(objectId: string, enabled: boolean) {
  return useQuery<AuditEvent[], ApiError>({
    queryKey: ["audit", objectId],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/audit-events", {
            params: { query: { object_id: objectId, limit: 100 } },
          }),
        )
      ).items,
    enabled,
  });
}
