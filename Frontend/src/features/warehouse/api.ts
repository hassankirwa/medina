//! Warehouse and dispatch calls (plan `sales-delivery` phase 3, API from phase 2): pick lists,
//! the packing check, the board and the Ready list, delivery runs with their dispatch and stop
//! outcomes, the kept scan of a stop, the delivery note and the counter hand-over. Every write
//! sends one Idempotency-Key per intent and the version it was read at.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { saveFile } from "../products/pricingApi";
import { ordersKey } from "../sales/api";
import { tasksKey } from "../tasks/api";

export type PickList = Schemas["PickListDto"];
export type PickListSummary = Schemas["PickListSummaryDto"];
export type PickLine = Schemas["PickLineDto"];
export type PickBatch = Schemas["PickBatchDto"];
export type ShortReason = Schemas["ShortReasonDto"];
export type WarehouseOrder = Schemas["WarehouseOrderDto"];
export type WarehouseLine = Schemas["WarehouseLineDto"];
export type Board = Schemas["BoardDto"];
export type StageCounts = Schemas["StageCountsDto"];
export type ReadyOrder = Schemas["ReadyOrderDto"];
export type ToPickOrder = Schemas["ToPickOrderDto"];
export type DeliveryRun = Schemas["DeliveryRunDto"];
export type RunSummary = Schemas["DeliveryRunSummaryDto"];
export type RunStop = Schemas["RunStopDto"];
export type RunStatus = Schemas["DeliveryRunStatusDto"];
export type StopStatus = Schemas["StopStatusDto"];
export type FailureReason = Schemas["FailureReasonDto"];
export type OutcomeRequest = Schemas["OutcomeRequest"];
export type RunRequest = Schemas["RunRequest"];

export const warehouseKey = ["warehouse"] as const;

/** After any write: the warehouse reads, the orders (status, quantities) and My Tasks. */
function useRefresh() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: warehouseKey });
    void qc.invalidateQueries({ queryKey: ordersKey });
    void qc.invalidateQueries({ queryKey: tasksKey });
  };
}

const key = (k: string) => ({ "Idempotency-Key": k });

// ------------------------------------------------------------------- reads

export function useBoard(siteId: string | undefined, date?: string) {
  return useQuery<Board, ApiError>({
    queryKey: [...warehouseKey, "board", siteId, date ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/warehouse/board", {
          params: { query: { site_id: siteId!, ...(date ? { date } : {}) } },
        }),
      ),
    enabled: !!siteId,
    placeholderData: keepPreviousData,
  });
}

export function usePickLists(siteId: string | undefined, status?: Schemas["PickListStatusDto"]) {
  return useQuery<Schemas["PickListPage"], ApiError>({
    queryKey: [...warehouseKey, "pick-lists", siteId, status ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/pick-lists", {
          params: { query: { site_id: siteId, ...(status ? { status } : {}), limit: 50 } },
        }),
      ),
    enabled: !!siteId,
  });
}

export function usePickList(id: string) {
  return useQuery<PickList, ApiError>({
    queryKey: [...warehouseKey, "pick-list", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/pick-lists/{pick_list_id}", { params: { path: { pick_list_id: id } } }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useWarehouseOrder(id: string) {
  return useQuery<WarehouseOrder, ApiError>({
    queryKey: [...warehouseKey, "order", id],
    queryFn: () =>
      call(api.GET("/api/v1/warehouse/orders/{order_id}", { params: { path: { order_id: id } } })),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useDeliveryNote(id: string) {
  return useQuery<WarehouseOrder, ApiError>({
    queryKey: [...warehouseKey, "note", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/warehouse/orders/{order_id}/delivery-note", {
          params: { path: { order_id: id } },
        }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useReady(siteId: string | undefined) {
  return useQuery<Schemas["ReadyList"], ApiError>({
    queryKey: [...warehouseKey, "ready", siteId],
    queryFn: () =>
      call(api.GET("/api/v1/warehouse/ready", { params: { query: { site_id: siteId! } } })),
    enabled: !!siteId,
  });
}

export function useToPick(siteId: string | undefined) {
  return useQuery<Schemas["ToPickList"], ApiError>({
    queryKey: [...warehouseKey, "to-pick", siteId],
    queryFn: () =>
      call(api.GET("/api/v1/warehouse/to-pick", { params: { query: { site_id: siteId! } } })),
    enabled: !!siteId,
  });
}

export function useRuns(siteId: string | undefined, status?: RunStatus) {
  return useQuery<Schemas["DeliveryRunPage"], ApiError>({
    queryKey: [...warehouseKey, "runs", siteId, status ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/delivery-runs", {
          params: { query: { site_id: siteId, ...(status ? { status } : {}), limit: 50 } },
        }),
      ),
    enabled: !!siteId,
  });
}

export function useRun(id: string) {
  return useQuery<DeliveryRun, ApiError>({
    queryKey: [...warehouseKey, "run", id],
    queryFn: () =>
      call(api.GET("/api/v1/delivery-runs/{run_id}", { params: { path: { run_id: id } } })),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

// ------------------------------------------------------------------- writes

export function useCreatePickList() {
  const refresh = useRefresh();
  return useMutation<PickList, ApiError, { siteId: string; orderIds: string[]; key: string }>({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/pick-lists", {
          params: { header: key(v.key) },
          body: { site_id: v.siteId, order_ids: v.orderIds },
        }),
      ),
    onSuccess: refresh,
  });
}

function usePickListSaved() {
  const qc = useQueryClient();
  const refresh = useRefresh();
  return (l: PickList) => {
    qc.setQueryData([...warehouseKey, "pick-list", l.id], l);
    refresh();
  };
}

export function usePickLine(listId: string) {
  const saved = usePickListSaved();
  return useMutation<
    PickList,
    ApiError,
    { lineNo: number; body: Schemas["PickLineRequest"]; key: string }
  >({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/pick-lists/{pick_list_id}/lines/{line_no}/pick", {
          params: { path: { pick_list_id: listId, line_no: v.lineNo }, header: key(v.key) },
          body: v.body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useShortLine(listId: string) {
  const saved = usePickListSaved();
  return useMutation<
    PickList,
    ApiError,
    { lineNo: number; body: Schemas["ShortLineRequest"]; key: string }
  >({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/pick-lists/{pick_list_id}/lines/{line_no}/short", {
          params: { path: { pick_list_id: listId, line_no: v.lineNo }, header: key(v.key) },
          body: v.body,
        }),
      ),
    onSuccess: saved,
  });
}

function useOrderSaved() {
  const qc = useQueryClient();
  const refresh = useRefresh();
  return (o: WarehouseOrder) => {
    qc.setQueryData([...warehouseKey, "order", o.id], o);
    refresh();
  };
}

export function usePack(orderId: string) {
  const saved = useOrderSaved();
  return useMutation<WarehouseOrder, ApiError, { body: Schemas["PackRequest"]; key: string }>({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/warehouse/orders/{order_id}/pack", {
          params: { path: { order_id: orderId }, header: key(v.key) },
          body: v.body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useSendBack(orderId: string) {
  const saved = useOrderSaved();
  return useMutation<WarehouseOrder, ApiError, { body: Schemas["SendBackRequest"]; key: string }>({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/warehouse/orders/{order_id}/send-back", {
          params: { path: { order_id: orderId }, header: key(v.key) },
          body: v.body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useHandOver(orderId: string) {
  const saved = useOrderSaved();
  return useMutation<WarehouseOrder, ApiError, { expected_version: number; key: string }>({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/warehouse/orders/{order_id}/hand-over", {
          params: { path: { order_id: orderId }, header: key(v.key) },
          body: { expected_version: v.expected_version },
        }),
      ),
    onSuccess: saved,
  });
}

function useRunSaved() {
  const qc = useQueryClient();
  const refresh = useRefresh();
  return (r: DeliveryRun) => {
    qc.setQueryData([...warehouseKey, "run", r.id], r);
    refresh();
  };
}

export function useCreateRun() {
  const saved = useRunSaved();
  return useMutation<DeliveryRun, ApiError, { body: RunRequest; key: string }>({
    mutationFn: (v) =>
      call(api.POST("/api/v1/delivery-runs", { params: { header: key(v.key) }, body: v.body })),
    onSuccess: saved,
  });
}

export function useReplaceRun(runId: string) {
  const saved = useRunSaved();
  return useMutation<DeliveryRun, ApiError, { body: Schemas["ReplaceRunRequest"]; key: string }>({
    mutationFn: (v) =>
      call(
        api.PUT("/api/v1/delivery-runs/{run_id}", {
          params: { path: { run_id: runId }, header: key(v.key) },
          body: v.body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useDispatchRun(runId: string) {
  const saved = useRunSaved();
  return useMutation<DeliveryRun, ApiError, { expected_version: number; key: string }>({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/delivery-runs/{run_id}/dispatch", {
          params: { path: { run_id: runId }, header: key(v.key) },
          body: { expected_version: v.expected_version },
        }),
      ),
    onSuccess: saved,
  });
}

export function useCancelRun(runId: string) {
  const saved = useRunSaved();
  return useMutation<
    DeliveryRun,
    ApiError,
    { expected_version: number; reason: string; key: string }
  >({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/delivery-runs/{run_id}/cancel", {
          params: { path: { run_id: runId }, header: key(v.key) },
          body: { expected_version: v.expected_version, reason: v.reason },
        }),
      ),
    onSuccess: saved,
  });
}

export function useStopOutcome(runId: string) {
  const saved = useRunSaved();
  return useMutation<DeliveryRun, ApiError, { stopNo: number; body: OutcomeRequest; key: string }>({
    mutationFn: (v) =>
      call(
        api.POST("/api/v1/delivery-runs/{run_id}/stops/{stop_no}/outcome", {
          params: { path: { run_id: runId, stop_no: v.stopNo }, header: key(v.key) },
          body: v.body,
        }),
      ),
    onSuccess: saved,
  });
}

/** Keeps the signed delivery note or a photo with a stop: the file itself is the body. */
export function useStopScan(runId: string) {
  const saved = useRunSaved();
  return useMutation<DeliveryRun, ApiError, { stopNo: number; file: File }>({
    mutationFn: (v) =>
      call(
        api.PUT("/api/v1/delivery-runs/{run_id}/stops/{stop_no}/scan", {
          params: { path: { run_id: runId, stop_no: v.stopNo } },
          // The body is the file's bytes, sent as is.
          body: v.file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": "application/octet-stream" },
        }),
      ),
    onSuccess: saved,
  });
}

/** Downloads a stop's kept scan (PDF or JPEG). */
export function useDownloadScan(runId: string) {
  return useMutation<string, ApiError, { stopNo: number; name: string }>({
    mutationFn: async ({ stopNo, name }) => {
      let file = name;
      const blob = await call<Blob>(
        api
          .GET("/api/v1/delivery-runs/{run_id}/stops/{stop_no}/scan", {
            params: { path: { run_id: runId, stop_no: stopNo } },
            parseAs: "blob",
          })
          .then((r) => {
            const pdf = r.response.headers.get("content-type")?.includes("pdf");
            file = `${name}.${pdf ? "pdf" : "jpg"}`;
            return r as unknown as { data?: Blob; error?: unknown; response: Response };
          }),
      );
      saveFile(blob, file);
      return file;
    },
  });
}
