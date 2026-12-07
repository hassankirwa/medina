//! Stock transfer calls (ADR 0014; plan `branch-pricing` phase 3): the list, one
//! transfer, drafting and editing, the steps (submit, approve, reject, cancel),
//! dispatch from picked batches, receipt with short and damaged quantities, and
//! settling a short as found or lost. Every write sends one Idempotency-Key per intent.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type Transfer = Schemas["TransferDto"];
export type TransferLine = Schemas["TransferLineDto"];
export type TransferPick = Schemas["TransferPickDto"];
export type TransferSummary = Schemas["TransferSummaryDto"];
export type TransferPage = Schemas["TransferPage"];
export type TransferStatus = Schemas["TransferStatusDto"];
export type TransferStep = Schemas["TransferStepDto"];
export type TransferStock = Schemas["TransferStockDto"];
export type TransferRequest = Schemas["TransferRequest"];
export type TransferPatch = Schemas["TransferPatch"];
export type PickRequest = Schemas["PickRequest"];
export type ReceivedPick = Schemas["ReceivedPickRequest"];
export type ResolutionKind = Schemas["ResolutionKindDto"];

export const transfersKey = ["transfers"] as const;

export interface TransferFilter {
  status?: TransferStatus;
  branch_id?: string;
  open_short?: boolean;
  limit?: number;
}

export function useTransfers(filter: TransferFilter) {
  return useQuery<TransferPage, ApiError>({
    queryKey: [...transfersKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/transfers", {
          params: {
            query: {
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.branch_id ? { branch_id: filter.branch_id } : {}),
              ...(filter.open_short ? { open_short: true } : {}),
              limit: filter.limit ?? 50,
            },
          },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useTransfer(id: string) {
  return useQuery<Transfer, ApiError>({
    queryKey: [...transfersKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/transfers/{transfer_id}", {
          params: { path: { transfer_id: id } },
        }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

function useSave() {
  const qc = useQueryClient();
  return (t: Transfer) => {
    qc.setQueryData([...transfersKey, "one", t.id], t);
    void qc.invalidateQueries({ queryKey: [...transfersKey, "list"] });
    // Dispatch and receipt move stock.
    if (t.status === "dispatched" || t.status === "received") {
      void qc.invalidateQueries({ queryKey: ["products-stock"] });
      void qc.invalidateQueries({ queryKey: ["stock"] });
    }
    // A receipt moves the branch's own cost, which branch prices are checked on.
    if (t.status === "received") void qc.invalidateQueries({ queryKey: ["pricing"] });
  };
}

export function useCreateTransfer() {
  const save = useSave();
  return useMutation<Transfer, ApiError, { body: TransferRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/transfers", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export function useUpdateTransfer(id: string) {
  const save = useSave();
  return useMutation<Transfer, ApiError, { body: TransferPatch; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.PATCH("/api/v1/transfers/{transfer_id}", {
          params: { path: { transfer_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export interface StepInput {
  step: TransferStep;
  expected_version: number;
  comment?: string;
  key: string;
}

export function useStepTransfer(id: string) {
  const save = useSave();
  return useMutation<Transfer, ApiError, StepInput>({
    mutationFn: ({ step, expected_version, comment, key }) =>
      call(
        api.POST("/api/v1/transfers/{transfer_id}/steps", {
          params: { path: { transfer_id: id }, header: { "Idempotency-Key": key } },
          body: { step, expected_version, comment: comment || null },
        }),
      ),
    onSuccess: save,
  });
}

export function useDispatchTransfer(id: string) {
  const save = useSave();
  return useMutation<
    Transfer,
    ApiError,
    { expected_version: number; picks: PickRequest[]; key: string }
  >({
    mutationFn: ({ expected_version, picks, key }) =>
      call(
        api.POST("/api/v1/transfers/{transfer_id}/dispatch", {
          params: { path: { transfer_id: id }, header: { "Idempotency-Key": key } },
          body: { expected_version, picks },
        }),
      ),
    onSuccess: save,
  });
}

export function useReceiveTransfer(id: string) {
  const save = useSave();
  return useMutation<
    Transfer,
    ApiError,
    { expected_version: number; location_id: string | null; picks: ReceivedPick[]; key: string }
  >({
    mutationFn: ({ expected_version, location_id, picks, key }) =>
      call(
        api.POST("/api/v1/transfers/{transfer_id}/receive", {
          params: { path: { transfer_id: id }, header: { "Idempotency-Key": key } },
          body: { expected_version, location_id, picks },
        }),
      ),
    onSuccess: save,
  });
}

export function useResolveTransfer(id: string) {
  const save = useSave();
  return useMutation<
    Transfer,
    ApiError,
    {
      expected_version: number;
      line_no: number;
      pick_no: number;
      kind: ResolutionKind;
      quantity: number;
      reason: string;
      key: string;
    }
  >({
    mutationFn: ({ key, ...body }) =>
      call(
        api.POST("/api/v1/transfers/{transfer_id}/resolutions", {
          params: { path: { transfer_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}
