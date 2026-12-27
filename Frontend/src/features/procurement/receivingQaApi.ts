//! Receiving, quarantine and QA (warehouse plan Phase 4): scans against a draft
//! receipt, pallets, the second count of a controlled delivery, QA reviews a second
//! person confirms, and receiving exceptions.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { procurementKey } from "./api";

export type ReceivingState = Schemas["ReceivingStateDto"];
export type ScanBody = Schemas["ReceiveScanRequest"];
export type ScanResult = Schemas["ReceiveScanDto"];
export type HandlingUnit = Schemas["HandlingUnitDto"];
export type Witness = Schemas["ReceiptWitnessDto"];
export type Review = Schemas["QualityReviewDto"];
export type ReviewBody = Schemas["QualityReviewRequest"];
export type QueueLine = Schemas["QueueLineDto"];
export type ReceivingException = Schemas["ReceivingExceptionDto"];
export type ReportBody = Schemas["ReportExceptionRequest"];
export type ResolveBody = Schemas["ResolveExceptionRequest"];
export type CloseAction = "confirm" | "refuse" | "withdraw";

const key = [...procurementKey, "receiving-qa"] as const;

/// Everything Phase 4 shows on one receipt; `receiving_qa` says whether the site runs it.
export function useReceivingState(receiptId: string | null | undefined) {
  return useQuery<ReceivingState, ApiError>({
    queryKey: [...key, "state", receiptId],
    queryFn: () =>
      call(
        api.GET("/api/v1/goods-receipts/{receipt_id}/receiving", {
          params: { path: { receipt_id: receiptId as string } },
        }),
      ),
    enabled: !!receiptId,
  });
}

function useRefresh() {
  const qc = useQueryClient();
  return () => qc.invalidateQueries({ queryKey: procurementKey });
}

export function useReceiveScan(receiptId: string) {
  const refresh = useRefresh();
  return useMutation<ScanResult, ApiError, { body: ScanBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/goods-receipts/{receipt_id}/scans", {
          params: { path: { receipt_id: receiptId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => void refresh(),
  });
}

export function useWitness(receiptId: string) {
  const refresh = useRefresh();
  return useMutation<Witness, ApiError, { version: number; key: string }>({
    mutationFn: ({ version, key }) =>
      call(
        api.POST("/api/v1/goods-receipts/{receipt_id}/witness", {
          params: { path: { receipt_id: receiptId }, header: { "Idempotency-Key": key } },
          body: { version },
        }),
      ),
    onSuccess: () => void refresh(),
  });
}

export function useCreateReview(receiptId: string) {
  const refresh = useRefresh();
  return useMutation<Review, ApiError, { body: ReviewBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/goods-receipts/{receipt_id}/quality-reviews", {
          params: { path: { receipt_id: receiptId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => void refresh(),
  });
}

export function useCloseReview() {
  const refresh = useRefresh();
  return useMutation<
    Review,
    ApiError,
    { id: string; action: CloseAction; version: number; note?: string; key: string }
  >({
    mutationFn: ({ id, action, version, note, key }) => {
      const init = {
        params: { path: { review_id: id }, header: { "Idempotency-Key": key } },
        body: { version, note: note ?? null },
      };
      switch (action) {
        case "confirm":
          return call(api.POST("/api/v1/quality-reviews/{review_id}/confirm", init));
        case "refuse":
          return call(api.POST("/api/v1/quality-reviews/{review_id}/refuse", init));
        case "withdraw":
          return call(api.POST("/api/v1/quality-reviews/{review_id}/withdraw", init));
      }
    },
    onSuccess: () => void refresh(),
  });
}

export function useQualityQueue(branchId: string | null | undefined) {
  return useQuery<QueueLine[], ApiError>({
    queryKey: [...key, "queue", branchId],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/quality-queue", {
            params: { query: { branch_id: branchId as string } },
          }),
        )
      ).items,
    enabled: !!branchId,
  });
}

export function useReceivingExceptions(filter: { receipt_id?: string; open?: boolean }) {
  return useQuery<ReceivingException[], ApiError>({
    queryKey: [...key, "exceptions", filter],
    queryFn: async () =>
      (await call(api.GET("/api/v1/receiving-exceptions", { params: { query: filter } }))).items,
  });
}

export function useReportException(receiptId: string) {
  const refresh = useRefresh();
  return useMutation<ReceivingException, ApiError, { body: ReportBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/goods-receipts/{receipt_id}/exceptions", {
          params: { path: { receipt_id: receiptId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => void refresh(),
  });
}

export function useResolveException() {
  const refresh = useRefresh();
  return useMutation<ReceivingException, ApiError, { id: string; body: ResolveBody; key: string }>({
    mutationFn: ({ id, body, key }) =>
      call(
        api.POST("/api/v1/receiving-exceptions/{exception_id}/resolve", {
          params: { path: { exception_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => void refresh(),
  });
}

/// Words for an exception kind.
export const EXCEPTION_KINDS: Record<string, string> = {
  unknown_item: "Unknown product",
  not_on_order: "Not on the order",
  over_delivery: "More than ordered",
  damaged: "Damaged",
  short_expiry: "Short expiry",
  temperature: "Temperature",
};

export const RESOLUTIONS: Record<string, string> = {
  return_to_supplier: "Return to supplier",
  accept: "Accept",
  order_amended: "Order amended",
  destroy: "Destroy",
};

/// The answer to a refused scan, in the words the backend gave.
export function scanMessage(r: ScanResult): string {
  if (r.result === "accepted") {
    if (r.kind === "pallet") return `Pallet ${r.sscc ?? ""} open: scan its cases.`;
    return `${r.quantity ?? ""} added to line ${r.order_line_no ?? ""}: ${r.sku_label ?? ""}, lot ${r.lot_number ?? ""}.`;
  }
  return r.refusal_message ?? r.refusal_code ?? "Refused";
}
