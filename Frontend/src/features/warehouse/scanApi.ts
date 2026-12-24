//! Products and scanning calls (warehouse plan Phase 3): a product's warehouse facts, a SKU's
//! pack levels, the gaps report, and scans with their log.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../api/client";
import { effectivePermissions } from "../me/access";

export type ProductHandling = Schemas["ProductHandlingDto"];
export type HandlingRequest = Schemas["ProductHandlingRequest"];
export type PackLevels = Schemas["SkuPackLevelsDto"];
export type PackLevelsRequest = Schemas["SkuPackLevelsRequest"];
export type GapReport = Schemas["GapReportDto"];
export type GapRow = Schemas["GapRowDto"];
export type ScanRequest = Schemas["ScanRequestDto"];
export type ScanResult = Schemas["ScanResultDto"];

const key = ["warehouse-scanning"] as const;

/** What `missing` means, in words. */
export const GAP_LABELS: Record<string, string> = {
  pack_level: "Pack level",
  pack_gtin: "Pack GTIN",
  case_size: "Case size",
  controlled_flag: "Controlled flag",
  temperature_limits: "Temperature limits",
};

export interface ScanAccess {
  /** Sites where the user may scan (identify). */
  sites: Array<{ id: string; name: string }>;
  /** Moves stock by scan at `site`. */
  move: (site: string) => boolean;
}

const SCAN_PERMS = [
  "warehouse.stock.move",
  "warehouse.labels.print",
  "warehouse.bins.manage",
  "inventory.stock.read",
];

/** Where the user may scan, the working branch first (plan 13). The API checks every call. */
export function scanAccess(me: Me): ScanAccess {
  return {
    sites: me.branches
      .filter((b) => b.branch.active && SCAN_PERMS.some((p) => b.permissions.includes(p)))
      .map((b) => b.branch)
      .sort((a, b) => Number(b.id === me.working_branch_id) - Number(a.id === me.working_branch_id))
      .map((b) => ({ id: b.id, name: b.name })),
    move: (site) =>
      me.branches.some(
        (b) => b.branch.id === site && b.permissions.includes("warehouse.stock.move"),
      ),
  };
}

export interface HandlingAccess {
  read: boolean;
  /** The pharmacist's flags (`warehouse.products.flag`). */
  flag: boolean;
  /** Pack levels, with the rest of the packaging (`catalogue.draft`). */
  packLevels: boolean;
}

export function handlingAccess(me: Me): HandlingAccess {
  const p = effectivePermissions(me);
  const draft = p.has("catalogue.draft");
  return {
    read: p.has("catalogue.read") || draft || p.has("catalogue.approve"),
    flag: p.has("warehouse.products.flag"),
    packLevels: draft,
  };
}

/** `20` → `2.0 °C`. */
export function celsius(tenths: number | null | undefined): string {
  if (tenths === null || tenths === undefined) return "–";
  return `${(tenths / 10).toFixed(1)} °C`;
}

/** `"2.5"` → `25`; null when blank; NaN when not a number with at most one decimal. */
export function tenthsOf(text: string): number | null {
  const t = text.trim().replace(",", ".");
  if (t === "") return null;
  if (!/^-?\d{1,2}(\.\d)?$/.test(t)) return Number.NaN;
  return Math.round(Number(t) * 10);
}

export function useProductHandling(productId: string, enabled = true) {
  return useQuery<ProductHandling, ApiError>({
    queryKey: [...key, "handling", productId],
    queryFn: () =>
      call(
        api.GET("/api/v1/products/{product_id}/handling", {
          params: { path: { product_id: productId } },
        }),
      ),
    enabled,
  });
}

export function useSaveHandling(productId: string) {
  const qc = useQueryClient();
  return useMutation<ProductHandling, ApiError, { body: HandlingRequest; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.PUT("/api/v1/products/{product_id}/handling", {
          params: { path: { product_id: productId }, header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: (h) => {
      qc.setQueryData([...key, "handling", productId], h);
      void qc.invalidateQueries({ queryKey: [...key, "gaps"] });
    },
  });
}

export function usePackLevels(skuId: string, enabled = true) {
  return useQuery<PackLevels, ApiError>({
    queryKey: [...key, "pack-levels", skuId],
    queryFn: () =>
      call(api.GET("/api/v1/skus/{sku_id}/pack-levels", { params: { path: { sku_id: skuId } } })),
    enabled,
  });
}

export function useSavePackLevels(skuId: string) {
  const qc = useQueryClient();
  return useMutation<PackLevels, ApiError, { body: PackLevelsRequest; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.PUT("/api/v1/skus/{sku_id}/pack-levels", {
          params: { path: { sku_id: skuId }, header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: (l) => {
      qc.setQueryData([...key, "pack-levels", skuId], l);
      void qc.invalidateQueries({ queryKey: [...key, "gaps"] });
    },
  });
}

export function useProductGaps(missing: string | null) {
  return useQuery<GapReport, ApiError>({
    queryKey: [...key, "gaps", missing ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/warehouse/product-gaps", {
          params: { query: missing ? { missing } : {} },
        }),
      ),
  });
}

export function useRecentScans(branchId: string | null) {
  return useQuery<ScanResult[], ApiError>({
    queryKey: [...key, "scans", branchId ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/scans", {
          params: { path: { branch_id: branchId ?? "" }, query: { limit: 20 } },
        }),
      ),
    enabled: !!branchId,
  });
}

export function useRecordScan() {
  const qc = useQueryClient();
  return useMutation<ScanResult, ApiError, { body: ScanRequest; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/scans", {
          params: { header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: (r) => {
      void qc.invalidateQueries({ queryKey: [...key, "scans", r.branch_id] });
    },
  });
}

/** A short tone: high for accepted, low for refused (plan 12). Silent where audio is absent. */
export function beep(ok: boolean) {
  const Ctx =
    typeof window === "undefined"
      ? undefined
      : (window.AudioContext ??
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext);
  if (!Ctx) return;
  try {
    const ctx = new Ctx();
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.frequency.value = ok ? 880 : 220;
    gain.gain.value = 0.08;
    osc.connect(gain).connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + (ok ? 0.12 : 0.35));
    osc.onended = () => void ctx.close();
  } catch {
    // No sound is better than a broken scan screen.
  }
}
