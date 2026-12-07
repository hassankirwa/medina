//! Pricing calls (phase 2): a SKU's prices and price history, price change
//! requests and their steps, and the governed pricing setting with its
//! proposals (BD-04, BD-42, ADR 0007).

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type SkuPrices = Schemas["SkuPricesDto"];
export type SkuPrice = Schemas["SkuPriceDto"];
export type SkuPricePage = Schemas["SkuPricePage"];
export type SaleUnit = Schemas["SaleUnitDto"];
export type SkuCost = Schemas["SkuCostDto"];
export type PriceLevel = Schemas["PriceLevelDto"];
export type PriceChange = Schemas["PriceChangeDto"];
export type PriceChangeLine = Schemas["PriceChangeLineDto"];
export type PriceChangeSummary = Schemas["PriceChangeSummaryDto"];
export type PriceChangePage = Schemas["PriceChangePage"];
export type PriceChangeRequest = Schemas["PriceChangeRequest"];
export type PriceChangePatch = Schemas["PriceChangePatch"];
export type PriceLineRequest = Schemas["PriceLineRequest"];
export type ProposalStatus = Schemas["ProposalStatusDto"];
export type PricingValues = Schemas["PricingValuesDto"];
export type PricingProposal = Schemas["PricingProposalDto"];
export type PricingSettings = Schemas["PricingSettingsDto"];
export type PricingProposalPage = Schemas["PricingProposalPage"];
export type ProposalStep = "submit" | "approve" | "reject" | "withdraw";
export type PriceSite = Schemas["PriceSiteDto"];
export type PriceSource = Schemas["PriceSourceDto"];
export type BranchPrices = Schemas["BranchPricesDto"];
export type SitePrices = Schemas["SitePricesDto"];
export type PriceListPage = Schemas["PriceListPageDto"];
export type PriceListRow = Schemas["PriceListRowDto"];
export type PriceFileFormat = Schemas["PriceFileFormatDto"];
export type PriceImportCheck = Schemas["PriceImportCheckDto"];
export type PriceImportRow = Schemas["PriceImportRowDto"];
export type ImportedPriceChangeRequest = Schemas["ImportedPriceChangeRequest"];

export const pricingKey = ["pricing"] as const;

export function useSkuPrices(skuId: string | null | undefined, branchId?: string | null) {
  return useQuery<SkuPrices, ApiError>({
    queryKey: [...pricingKey, "sku", skuId, "prices", branchId ?? null],
    queryFn: () =>
      call(
        api.GET("/api/v1/skus/{sku_id}/prices", {
          params: {
            path: { sku_id: skuId ?? "" },
            query: branchId ? { branch_id: branchId } : {},
          },
        }),
      ),
    enabled: !!skuId,
    staleTime: 30_000,
  });
}

/** A SKU's prices at every site, main warehouse first (BD-44). */
export function useBranchPrices(skuId: string | null | undefined, enabled = true) {
  return useQuery<BranchPrices, ApiError>({
    queryKey: [...pricingKey, "sku", skuId, "branch-prices"],
    queryFn: () =>
      call(
        api.GET("/api/v1/skus/{sku_id}/branch-prices", {
          params: { path: { sku_id: skuId ?? "" } },
        }),
      ),
    enabled: enabled && !!skuId,
    staleTime: 30_000,
  });
}

export interface PriceListFilter {
  branch_id?: string;
  level?: PriceLevel;
  branch_only?: boolean;
  below_minimum?: boolean;
  margin_flagged?: boolean;
  offset?: number;
  limit?: number;
}

/** The price lists screen: what each site sells each priced SKU and unit at. */
export function usePriceList(filter: PriceListFilter, enabled = true) {
  return useQuery<PriceListPage, ApiError>({
    queryKey: [...pricingKey, "price-list", filter],
    queryFn: () => call(api.GET("/api/v1/price-lists", { params: { query: filter } })),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function useSkuPriceHistory(
  skuId: string | null | undefined,
  filter: { branch_id?: string; level?: PriceLevel; unit_code?: string; limit?: number },
) {
  return useQuery<SkuPricePage, ApiError>({
    queryKey: [...pricingKey, "sku", skuId, "history", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/skus/{sku_id}/prices/history", {
          params: { path: { sku_id: skuId ?? "" }, query: filter },
        }),
      ),
    enabled: !!skuId,
    placeholderData: keepPreviousData,
  });
}

export interface PriceChangeFilter {
  status?: ProposalStatus;
  sku_id?: string;
  branch_id?: string;
  limit?: number;
}

export function usePriceChanges(filter: PriceChangeFilter, enabled = true) {
  return useQuery<PriceChangePage, ApiError>({
    queryKey: [...pricingKey, "changes", filter],
    queryFn: () => call(api.GET("/api/v1/price-changes", { params: { query: filter } })),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function usePriceChange(id: string) {
  return useQuery<PriceChange, ApiError>({
    queryKey: [...pricingKey, "change", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/price-changes/{price_change_id}", {
          params: { path: { price_change_id: id } },
        }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

function useSaveChange() {
  const qc = useQueryClient();
  return (change: PriceChange) => {
    qc.setQueryData([...pricingKey, "change", change.id], change);
    void qc.invalidateQueries({ queryKey: [...pricingKey, "changes"] });
    void qc.invalidateQueries({ queryKey: [...pricingKey, "sku", change.sku_id] });
    void qc.invalidateQueries({ queryKey: [...pricingKey, "price-list"] });
    // A customer price agreement's request: its agreement and the customer's prices move too.
    if (change.agreement) void qc.invalidateQueries({ queryKey: [...pricingKey, "agreements"] });
  };
}

export function useCreatePriceChange() {
  const save = useSaveChange();
  return useMutation<PriceChange, ApiError, { body: PriceChangeRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/price-changes", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export function useUpdatePriceChange(id: string) {
  const save = useSaveChange();
  return useMutation<PriceChange, ApiError, PriceChangePatch>({
    mutationFn: (body) =>
      call(
        api.PATCH("/api/v1/price-changes/{price_change_id}", {
          params: { path: { price_change_id: id } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export interface StepChangeInput {
  id: string;
  step: ProposalStep;
  expected_version: number;
  comment?: string;
  override_below_minimum?: boolean;
  key: string;
}

export function useStepPriceChange() {
  const save = useSaveChange();
  const qc = useQueryClient();
  return useMutation<PriceChange, ApiError, StepChangeInput>({
    mutationFn: ({ id, step, key, expected_version, comment, override_below_minimum }) =>
      call(
        api.POST("/api/v1/price-changes/{price_change_id}/{step}", {
          params: { path: { price_change_id: id, step }, header: { "Idempotency-Key": key } },
          body: {
            expected_version,
            comment: comment || null,
            ...(override_below_minimum ? { override_below_minimum: true } : {}),
          },
        }),
      ),
    onSuccess: (change) => {
      save(change);
      // Approved prices show on the products list and the price list.
      if (change.status === "approved")
        void qc.invalidateQueries({ queryKey: ["products-stock", "list"] });
    },
  });
}

// ------------------------------------------------------------ import and export

/** The file name from `Content-Disposition`, else the fallback. */
export function fileNameOf(response: Response, fallback: string): string {
  const header = response.headers.get("Content-Disposition") ?? "";
  const m = /filename\*?=(?:UTF-8'')?"?([^";]+)"?/i.exec(header);
  return m?.[1] ? decodeURIComponent(m[1]) : fallback;
}

/** Hand a downloaded file to the browser. */
export function saveFile(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 0);
}

export interface PriceExport {
  /** A branch's own list; left out for the organization list. */
  branch_id?: string;
  level?: PriceLevel;
  format: PriceFileFormat;
}

/** One list's prices today as .xlsx or .csv, saved by the browser. */
export function useExportPriceList() {
  return useMutation<string, ApiError, PriceExport>({
    mutationFn: async (query) => {
      let name = `prices.${query.format}`;
      const blob = await call<Blob>(
        api.GET("/api/v1/price-lists/export", { params: { query }, parseAs: "blob" }).then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}

/** The blank import template. */
export function useDownloadPriceTemplate() {
  return useMutation<string, ApiError, PriceFileFormat>({
    mutationFn: async (format) => {
      let name = `price-import-template.${format}`;
      const blob = await call<Blob>(
        api
          .GET("/api/v1/price-lists/template", { params: { query: { format } }, parseAs: "blob" })
          .then((r) => {
            name = fileNameOf(r.response, name);
            return r as unknown as { data?: Blob; error?: unknown; response: Response };
          }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}

/** The file's column for each field; a field left out is matched by name. */
export interface ColumnChoice {
  product_code?: string;
  branch_code?: string;
  price_level?: string;
  new_price?: string;
  effective_date?: string;
}

export const IMPORT_FIELDS = [
  "product_code",
  "branch_code",
  "price_level",
  "new_price",
  "effective_date",
] as const satisfies ReadonlyArray<keyof ColumnChoice>;
export type ImportField = (typeof IMPORT_FIELDS)[number];

/** Read a file and check every row against today's prices. Nothing is stored. */
export function useCheckPriceImport() {
  return useMutation<
    PriceImportCheck,
    ApiError,
    { file: File; effective_from?: string; columns: ColumnChoice }
  >({
    mutationFn: ({ file, effective_from, columns }) =>
      call(
        api.POST("/api/v1/price-lists/import/check", {
          params: { query: { file_name: file.name, effective_from, ...columns } },
          // The body is the file's bytes, sent as is.
          body: file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": "application/octet-stream" },
        }),
      ),
  });
}

/** A draft request from a checked file's Ok rows. */
export function useCreateImportedChange() {
  const save = useSaveChange();
  return useMutation<PriceChange, ApiError, { body: ImportedPriceChangeRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/price-changes/import", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

// ------------------------------------------------------------ pricing setting

export function usePricingSettings(enabled = true) {
  return useQuery<PricingSettings, ApiError>({
    queryKey: [...pricingKey, "settings"],
    queryFn: () => call(api.GET("/api/v1/settings/pricing")),
    enabled,
  });
}

export function usePricingHistory(limit: number, enabled = true) {
  return useQuery<PricingProposalPage, ApiError>({
    queryKey: [...pricingKey, "settings", "history", limit],
    queryFn: () =>
      call(api.GET("/api/v1/settings/pricing/history", { params: { query: { limit } } })),
    enabled,
    placeholderData: keepPreviousData,
  });
}

function useSettingsChanged() {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries({ queryKey: pricingKey });
}

export function useProposePricing() {
  const changed = useSettingsChanged();
  return useMutation<
    PricingProposal,
    ApiError,
    { value: PricingValues; comment: string; key: string }
  >({
    mutationFn: ({ value, comment, key }) =>
      call(
        api.POST("/api/v1/settings/pricing/proposals", {
          params: { header: { "Idempotency-Key": key } },
          body: { value, comment },
        }),
      ),
    onSuccess: changed,
  });
}

export function useUpdatePricingProposal() {
  const changed = useSettingsChanged();
  return useMutation<
    PricingProposal,
    ApiError,
    { id: string; expected_version: number; value?: PricingValues; comment?: string }
  >({
    mutationFn: ({ id, ...body }) =>
      call(
        api.PATCH("/api/v1/settings/pricing/proposals/{proposal_id}", {
          params: { path: { proposal_id: id } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useStepPricingProposal() {
  const changed = useSettingsChanged();
  return useMutation<
    PricingProposal,
    ApiError,
    { id: string; step: ProposalStep; comment?: string; key: string }
  >({
    mutationFn: ({ id, step, comment, key }) =>
      call(
        api.POST("/api/v1/settings/pricing/proposals/{proposal_id}/{step}", {
          params: { path: { proposal_id: id, step }, header: { "Idempotency-Key": key } },
          body: { comment: comment || null },
        }),
      ),
    onSuccess: changed,
  });
}
