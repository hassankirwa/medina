//! Compliance and codes calls (warehouse plan section 9): settings by key with history, site
//! codes and licences, feature flags, labels, the go-live checklist, and the GS1 parser.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";
import { effectivePermissions } from "../../me/access";

export type ComplianceSettings = Schemas["ComplianceSettingsDto"];
export type SiteCompliance = Schemas["SiteComplianceDto"];
export type HistoryEntry = Schemas["ComplianceHistoryDto"];
export type IssuedLabel = Schemas["IssuedLabelDto"];
export type GoLiveChecklist = Schemas["GoLiveChecklistDto"];
export type ParsedBarcode = Schemas["ParsedBarcodeDto"];

const key = ["compliance"] as const;

export interface ComplianceAccess {
  read: boolean;
  manage: boolean;
}

/** Plan 9.1: admins change; quality, finance, directors and auditors view. */
export function complianceAccess(me: Me): ComplianceAccess {
  const p = effectivePermissions(me);
  const manage = p.has("compliance.manage");
  return { read: manage || p.has("compliance.read"), manage };
}

/** Demo or live, for the banner on every screen. */
export function useComplianceStatus(enabled = true) {
  return useQuery<Schemas["ComplianceStatusDto"], ApiError>({
    queryKey: [...key, "status"],
    queryFn: () => call(api.GET("/api/v1/compliance/status")),
    enabled,
    staleTime: 5 * 60_000,
    retry: false,
  });
}

export function useComplianceSettings(enabled = true) {
  return useQuery<ComplianceSettings, ApiError>({
    queryKey: [...key, "settings"],
    queryFn: () => call(api.GET("/api/v1/compliance/settings")),
    enabled,
  });
}

export function useUpdateComplianceSettings() {
  const qc = useQueryClient();
  return useMutation<ComplianceSettings, ApiError, Schemas["UpdateComplianceSettingsRequest"]>({
    mutationFn: (body) => call(api.PATCH("/api/v1/compliance/settings", { body })),
    onSuccess: (data) => {
      qc.setQueryData([...key, "settings"], data);
      void qc.invalidateQueries({ queryKey: key });
    },
  });
}

export function useComplianceSites(enabled = true) {
  return useQuery<SiteCompliance[], ApiError>({
    queryKey: [...key, "sites"],
    queryFn: () => call(api.GET("/api/v1/compliance/sites")),
    enabled,
  });
}

export function useUpdateSite() {
  const qc = useQueryClient();
  return useMutation<
    SiteCompliance,
    ApiError,
    { branchId: string; body: Schemas["UpdateSiteComplianceRequest"] }
  >({
    mutationFn: ({ branchId, body }) =>
      call(
        api.PATCH("/api/v1/compliance/sites/{branch_id}", {
          params: { path: { branch_id: branchId } },
          body,
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useSetFeature() {
  const qc = useQueryClient();
  return useMutation<
    SiteCompliance,
    ApiError,
    { branchId: string; flag: string; enabled: boolean; reason: string }
  >({
    mutationFn: ({ branchId, flag, enabled, reason }) =>
      call(
        api.PUT("/api/v1/compliance/sites/{branch_id}/features/{flag}", {
          params: { path: { branch_id: branchId, flag } },
          body: { enabled, reason },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useComplianceHistory(branchId?: string, enabled = true) {
  return useQuery<Schemas["ComplianceHistoryPage"], ApiError>({
    queryKey: [...key, "history", branchId ?? "all"],
    queryFn: () =>
      call(
        api.GET("/api/v1/compliance/history", {
          params: { query: { branch_id: branchId, limit: 50 } },
        }),
      ),
    enabled,
  });
}

export function useLabels(enabled = true) {
  return useQuery<Schemas["IssuedLabelPage"], ApiError>({
    queryKey: [...key, "labels"],
    queryFn: () => call(api.GET("/api/v1/compliance/labels", { params: { query: { limit: 20 } } })),
    enabled,
  });
}

export function useIssueLabel() {
  const qc = useQueryClient();
  return useMutation<IssuedLabel, ApiError, { body: Schemas["IssueLabelRequest"]; key: string }>({
    mutationFn: ({ body, key: idem }) =>
      call(
        api.POST("/api/v1/compliance/labels", {
          params: { header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useGoLiveChecklist(enabled = true) {
  return useQuery<GoLiveChecklist, ApiError>({
    queryKey: [...key, "go-live"],
    queryFn: () => call(api.GET("/api/v1/compliance/go-live")),
    enabled,
  });
}

export function useRequestGoLive() {
  const qc = useQueryClient();
  return useMutation<Schemas["GoLiveRequestDto"], ApiError, { reason: string; key: string }>({
    mutationFn: ({ reason, key: idem }) =>
      call(
        api.POST("/api/v1/compliance/go-live", {
          params: { header: { "Idempotency-Key": idem } },
          body: { reason },
        }),
      ),
    onSettled: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useParseBarcode() {
  return useMutation<ParsedBarcode, ApiError, string>({
    mutationFn: (text) => call(api.POST("/api/v1/gs1/parse", { body: { text } })),
  });
}
