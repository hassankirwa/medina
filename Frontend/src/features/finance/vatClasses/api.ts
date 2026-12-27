//! Products' VAT classes (plan `finance-revision` F4, 10B): finance proposes a product's class
//! from its HS code, a second person approves or rejects it; the products still without one;
//! and a month's sales by VAT class for the VAT return.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";

export type VatClass = Schemas["VatClassDto"];
export type VatClassProposal = Schemas["VatClassProposalRequest"];
export type Unclassified = Schemas["UnclassifiedProductDto"];
export type VatClassSales = Schemas["VatClassSalesDto"];
export type Decision = "approve" | "reject" | "withdraw";

export const VAT_CLASSES = ["standard", "zero_rated", "exempt"] as const;

export const VAT_CLASS_LABEL: Record<string, string> = {
  standard: "Standard (16%)",
  zero_rated: "Zero-rated",
  exempt: "Exempt",
};

export const VAT_STATUS_LABEL: Record<string, string> = {
  proposed: "Waiting for approval",
  approved: "Approved",
  rejected: "Rejected",
  withdrawn: "Withdrawn",
};

export const VAT_ERROR: Record<string, string> = {
  VAT_CLASS_PENDING: "A class for this product is already waiting for a decision.",
  VAT_CLASS_DECIDED: "Someone has already decided this one.",
  VAT_CLASS_SAME_DAY: "This product already has a class from that day. Pick another start day.",
  SELF_APPROVAL: "You proposed this one, so someone else has to approve or reject it.",
  PRODUCT_NOT_CLASSIFIED:
    "A product has no approved VAT class yet. Finance proposes one and a second person approves it.",
};

const key = ["vat-classes"] as const;

export function useVatClasses(status?: string) {
  return useQuery<VatClass[], ApiError>({
    queryKey: [...key, "list", status ?? "all"],
    queryFn: () => call(api.GET("/api/v1/finance/vat-classes", { params: { query: { status } } })),
  });
}

export function useUnclassified() {
  return useQuery<Unclassified[], ApiError>({
    queryKey: [...key, "unclassified"],
    queryFn: () => call(api.GET("/api/v1/finance/vat-classes/unclassified")),
  });
}

export function useSalesByVatClass(month: string) {
  return useQuery<VatClassSales, ApiError>({
    queryKey: [...key, "sales", month],
    queryFn: () =>
      call(api.GET("/api/v1/finance/reports/sales-by-vat-class", { params: { query: { month } } })),
    enabled: /^\d{4}-\d{2}$/.test(month),
  });
}

export function useProposeVatClass() {
  const qc = useQueryClient();
  return useMutation<VatClass[], ApiError, { body: VatClassProposal; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/finance/vat-classes", {
          params: { header: { "Idempotency-Key": idem } },
          body: { proposals: [body] },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useDecideVatClass() {
  const qc = useQueryClient();
  return useMutation<
    VatClass,
    ApiError,
    { vc: VatClass; action: Decision; note?: string; idem: string }
  >({
    mutationFn: ({ vc, action, note, idem }) =>
      call(
        api.POST("/api/v1/finance/vat-classes/{id}/decision", {
          params: { path: { id: vc.id }, header: { "Idempotency-Key": idem } },
          body: { action, expected_version: vc.version, note: note?.trim() || null },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}
