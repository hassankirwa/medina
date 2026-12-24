//! Sites and locations calls (warehouse plan Phase 2): a site's zones and bins, the bin
//! generator, retiring bins, old codes that lead to new bins, location lookup, and labels.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";
import { fileNameOf, saveFile } from "../../products/pricingApi";

export type SiteZones = Schemas["SiteZonesDto"];
export type Zone = Schemas["ZoneDto"];
export type Bin = Schemas["BinDto"];
export type BinPage = Schemas["BinPage"];
export type BinRange = Schemas["BinRangeDto"];
export type GenerateResult = Schemas["GenerateBinsResult"];
export type LocationLookup = Schemas["LocationLookupDto"];

const key = ["sites-locations"] as const;

export interface LocationsAccess {
  /** Can see the site's zones and bins. */
  read: boolean;
  /** Generates, retires and maps old codes. */
  manage: boolean;
  /** Prints labels and signs. */
  print: boolean;
}

/** What the user may do at `branchId` (plan 13). The API checks every call. */
export function locationsAccess(me: Me, branchId: string | null): LocationsAccess {
  const at = me.branches.find((b) => b.branch.id === branchId)?.permissions ?? [];
  const manage = at.includes("warehouse.bins.manage");
  const print = at.includes("warehouse.labels.print");
  return { read: manage || print || at.includes("inventory.stock.read"), manage, print };
}

/** The branches where the user can see bins, for the site picker. */
export function locationSites(me: Me) {
  return me.branches
    .filter((b) =>
      ["warehouse.bins.manage", "warehouse.labels.print", "inventory.stock.read"].some((p) =>
        b.permissions.includes(p),
      ),
    )
    .map((b) => b.branch)
    .filter((b) => b.active);
}

export function useSiteZones(branchId: string | null, enabled = true) {
  return useQuery<SiteZones, ApiError>({
    queryKey: [...key, "zones", branchId ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/zones", {
          params: { path: { branch_id: branchId ?? "" } },
        }),
      ),
    enabled: enabled && !!branchId,
  });
}

export function useZoneBins(branchId: string | null, zone: string | null, after?: string) {
  return useQuery<BinPage, ApiError>({
    queryKey: [...key, "bins", branchId ?? "", zone ?? "", after ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/bins", {
          params: {
            path: { branch_id: branchId ?? "" },
            query: { zone: zone ?? undefined, limit: 200, after },
          },
        }),
      ),
    enabled: !!branchId && !!zone,
  });
}

export function useHqLayout(enabled: boolean) {
  return useQuery<BinRange[], ApiError>({
    queryKey: [...key, "hq-layout"],
    queryFn: () => call(api.GET("/api/v1/warehouse/bin-layouts/hq")),
    enabled,
    staleTime: Infinity,
  });
}

export function useGenerateBins(branchId: string) {
  const qc = useQueryClient();
  return useMutation<
    GenerateResult,
    ApiError,
    { ranges: BinRange[]; dryRun: boolean; idem: string }
  >({
    mutationFn: ({ ranges, dryRun, idem }) =>
      call(
        api.POST("/api/v1/branches/{branch_id}/bins/generate", {
          params: {
            path: { branch_id: branchId },
            header: dryRun ? {} : { "Idempotency-Key": idem },
          },
          body: { ranges, dry_run: dryRun },
        }),
      ),
    onSuccess: (r) => {
      if (!r.dry_run) void qc.invalidateQueries({ queryKey: key });
    },
  });
}

export function useSetBinActive() {
  const qc = useQueryClient();
  return useMutation<Bin, ApiError, { id: string; body: Schemas["SetLocationActiveRequest"] }>({
    mutationFn: ({ id, body }) =>
      call(
        api.PATCH("/api/v1/locations/{location_id}/active", {
          params: { path: { location_id: id } },
          body,
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useAddAlias() {
  const qc = useQueryClient();
  return useMutation<Bin, ApiError, { id: string; body: Schemas["AddLocationAliasRequest"] }>({
    mutationFn: ({ id, body }) =>
      call(
        api.POST("/api/v1/locations/{location_id}/aliases", {
          params: { path: { location_id: id } },
          body,
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useLookupLocation() {
  return useMutation<LocationLookup, ApiError, string>({
    mutationFn: (code) =>
      call(api.GET("/api/v1/locations/lookup", { params: { query: { code } } })),
  });
}

type PdfKind = "labels" | "aisle-signs";

/** Downloads bin labels or aisle signs for one zone (or one aisle of it). */
export function useDownloadLabels(branchId: string) {
  return useMutation<string, ApiError, { kind: PdfKind; zone: string; aisle?: string }>({
    mutationFn: async ({ kind, zone, aisle }) => {
      let name = `${kind}-${zone}.pdf`;
      const params = { path: { branch_id: branchId }, query: { zone, aisle } };
      const request =
        kind === "labels"
          ? api.GET("/api/v1/branches/{branch_id}/bins/labels", { params, parseAs: "blob" })
          : api.GET("/api/v1/branches/{branch_id}/bins/aisle-signs", {
              params,
              parseAs: "blob",
            });
      const blob = await call<Blob>(
        request.then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}

/** Issues a zone sign (GS1 DataMatrix of the site's GLN and the zone) and downloads it. */
export function useZoneSign(branchId: string) {
  return useMutation<string, ApiError, { zone: string; idem: string }>({
    mutationFn: async ({ zone, idem }) => {
      const label = await call(
        api.POST("/api/v1/compliance/labels", {
          params: { header: { "Idempotency-Key": idem } },
          body: { branch_id: branchId, kind: "zone", zone },
        }),
      );
      let name = `zone-sign-${zone}.pdf`;
      const blob = await call<Blob>(
        api
          .GET("/api/v1/compliance/labels/{label_id}/pdf", {
            params: { path: { label_id: label.id } },
            parseAs: "blob",
          })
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
