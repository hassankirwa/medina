//! Stock count calls (plan `stock-take`, ADR 0018): the list, one count with its sheet,
//! starting a count, saving a line or adding found stock, and the steps (submit, recount,
//! approve, cancel, lift the freeze). Every write sends one Idempotency-Key per intent.
//! A line save answers the line only, so it is written into the cached count in place.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";

export type StockCount = Schemas["StockCountDto"];
export type StockCountSummary = Schemas["StockCountSummaryDto"];
export type StockCountPage = Schemas["StockCountPage"];
export type CountLine = Schemas["CountLineDto"];
export type LineCount = Schemas["LineCountDto"];
export type CountStatus = Schemas["CountStatusDto"];
export type StartCountRequest = Schemas["StartCountRequest"];
export type FoundLineRequest = Schemas["FoundLineRequest"];
export type LineReason = Schemas["LineReasonRequest"];

export const countsKey = ["stock-counts"] as const;

export interface CountFilter {
  status?: CountStatus;
  site_id?: string;
  limit?: number;
}

export function useStockCounts(filter: CountFilter) {
  return useQuery<StockCountPage, ApiError>({
    queryKey: [...countsKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/stock-counts", {
          params: {
            query: {
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.site_id ? { site_id: filter.site_id } : {}),
              limit: filter.limit ?? 50,
            },
          },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useStockCount(id: string) {
  return useQuery<StockCount, ApiError>({
    queryKey: [...countsKey, "one", id],
    queryFn: () =>
      call(api.GET("/api/v1/stock-counts/{count_id}", { params: { path: { count_id: id } } })),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

function useSave() {
  const qc = useQueryClient();
  return (c: StockCount) => {
    qc.setQueryData([...countsKey, "one", c.id], c);
    void qc.invalidateQueries({ queryKey: [...countsKey, "list"] });
    // Approval posts the variances: stock figures, movements and tasks move.
    if (c.status === "posted") {
      void qc.invalidateQueries({ queryKey: ["stock"] });
      void qc.invalidateQueries({ queryKey: ["products-stock"] });
    }
    void qc.invalidateQueries({ queryKey: ["my-tasks"] });
  };
}

/** Writes a saved line into the cached count, with the progress it changes. */
function usePutLine(countId: string) {
  const qc = useQueryClient();
  return (line: CountLine) => {
    qc.setQueryData<StockCount>([...countsKey, "one", countId], (c) => {
      if (!c) return c;
      const known = c.lines.some((l) => l.id === line.id);
      const lines = known ? c.lines.map((l) => (l.id === line.id ? line : l)) : [...c.lines, line];
      return {
        ...c,
        lines,
        line_count: lines.length,
        counted_count: lines.filter((l) => l.counted_base != null).length,
      };
    });
    void qc.invalidateQueries({ queryKey: [...countsKey, "list"] });
  };
}

export function useStartCount() {
  const save = useSave();
  return useMutation<StockCount, ApiError, { body: StartCountRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/stock-counts", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export interface SaveLineInput {
  line_id: string;
  quantity: number;
  unit: string | null;
  expected_version: number;
  key: string;
}

export function useSaveLine(countId: string) {
  const put = usePutLine(countId);
  return useMutation<CountLine, ApiError, SaveLineInput>({
    mutationFn: ({ line_id, key, ...body }) =>
      call(
        api.PUT("/api/v1/stock-counts/{count_id}/lines/{line_id}", {
          params: {
            path: { count_id: countId, line_id },
            header: { "Idempotency-Key": key },
          },
          body,
        }),
      ),
    onSuccess: put,
  });
}

export function useAddFoundLine(countId: string) {
  const put = usePutLine(countId);
  return useMutation<CountLine, ApiError, { body: FoundLineRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/stock-counts/{count_id}/lines", {
          params: { path: { count_id: countId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: put,
  });
}

export function useSubmitCount(countId: string) {
  const save = useSave();
  return useMutation<StockCount, ApiError, { expected_version: number; key: string }>({
    mutationFn: ({ expected_version, key }) =>
      call(
        api.POST("/api/v1/stock-counts/{count_id}/submit", {
          params: { path: { count_id: countId }, header: { "Idempotency-Key": key } },
          body: { expected_version },
        }),
      ),
    onSuccess: save,
  });
}

export function useRecount(countId: string) {
  const save = useSave();
  return useMutation<
    StockCount,
    ApiError,
    { expected_version: number; line_ids: string[]; key: string }
  >({
    mutationFn: ({ key, ...body }) =>
      call(
        api.POST("/api/v1/stock-counts/{count_id}/recount", {
          params: { path: { count_id: countId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export function useApproveCount(countId: string) {
  const save = useSave();
  return useMutation<
    StockCount,
    ApiError,
    { expected_version: number; reason: string | null; lines: LineReason[]; key: string }
  >({
    mutationFn: ({ key, ...body }) =>
      call(
        api.POST("/api/v1/stock-counts/{count_id}/approve", {
          params: { path: { count_id: countId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export type ReasonStep = "cancel" | "lift-freeze";

export function useReasonStep(countId: string) {
  const save = useSave();
  return useMutation<
    StockCount,
    ApiError,
    { step: ReasonStep; expected_version: number; reason: string; key: string }
  >({
    mutationFn: ({ step, key, ...body }) =>
      call(
        step === "cancel"
          ? api.POST("/api/v1/stock-counts/{count_id}/cancel", {
              params: { path: { count_id: countId }, header: { "Idempotency-Key": key } },
              body,
            })
          : api.POST("/api/v1/stock-counts/{count_id}/lift-freeze", {
              params: { path: { count_id: countId }, header: { "Idempotency-Key": key } },
              body,
            }),
      ),
    onSuccess: save,
  });
}
