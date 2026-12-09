//! Month-end calls (plan `finance` phase 9; designs A1, A2, J3): months and their checklist,
//! the steps that close and re-open them, the summary journals and their export, and manual
//! adjustments. Every step carries an Idempotency-Key and the version last read.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { fileNameOf, saveFile } from "../../products/pricingApi";
import { tasksKey } from "../../tasks/api";
import { financeKey, receivablesKey } from "../api";
import type {
  Adjustment,
  AdjustmentStatus,
  AdjustmentStep,
  FinanceExport,
  JournalSummary,
  Period,
  PeriodStep,
  PeriodView,
} from "./close";

const periodsKey = [...financeKey, "periods"] as const;
const adjustmentsKey = [...financeKey, "adjustments"] as const;

export function usePeriods() {
  return useQuery<Period[], ApiError>({
    queryKey: periodsKey,
    queryFn: async () => (await call(api.GET("/api/v1/finance/periods"))).items,
  });
}

export function usePeriod(month: string | undefined) {
  return useQuery<PeriodView, ApiError>({
    queryKey: [...periodsKey, month],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/periods/{month}", {
          params: { path: { month: month as string } },
        }),
      ),
    enabled: !!month,
    placeholderData: keepPreviousData,
  });
}

export function usePeriodStep() {
  const qc = useQueryClient();
  return useMutation<
    PeriodView,
    ApiError,
    {
      month: string;
      step: PeriodStep;
      expected_version: number;
      comment?: string | null;
      key: string;
    }
  >({
    mutationFn: ({ month, step, expected_version, comment, key }) =>
      call(
        api.POST("/api/v1/finance/periods/{month}/{step}", {
          params: { path: { month, step }, header: { "Idempotency-Key": key } },
          body: { expected_version, comment: comment ?? null },
        }),
      ),
    onSuccess: (view) => {
      qc.setQueryData([...periodsKey, view.period.month], view);
      void qc.invalidateQueries({ queryKey: periodsKey });
    },
  });
}

export function useJournalSummary(month: string | undefined) {
  return useQuery<JournalSummary, ApiError>({
    queryKey: [...periodsKey, month, "summary"],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/periods/{month}/summary", {
          params: { path: { month: month as string } },
        }),
      ),
    enabled: !!month,
    placeholderData: keepPreviousData,
  });
}

export function useExports(month: string | undefined) {
  return useQuery<FinanceExport[], ApiError>({
    queryKey: [...periodsKey, month, "exports"],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/finance/periods/{month}/exports", {
            params: { path: { month: month as string } },
          }),
        )
      ).items,
    enabled: !!month,
  });
}

/** Downloads the month's summary journals as .csv or .xlsx; the history keeps the export. */
export function useExportJournals() {
  const qc = useQueryClient();
  return useMutation<string, ApiError, { month: string; format: "csv" | "xlsx" }>({
    mutationFn: async ({ month, format }) => {
      let name = `journals-${month}.${format}`;
      const blob = await call<Blob>(
        api
          .POST("/api/v1/finance/periods/{month}/exports", {
            params: { path: { month }, query: { format } },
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
    onSuccess: (_, { month }) => {
      void qc.invalidateQueries({ queryKey: [...periodsKey, month, "exports"] });
    },
  });
}

export function useAdjustments(status: AdjustmentStatus | undefined) {
  return useQuery<Schemas["ManualAdjustmentPage"], ApiError>({
    queryKey: [...adjustmentsKey, "list", status],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/adjustments", {
          params: { query: { status, limit: 100 } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useAdjustment(id: string) {
  return useQuery<Adjustment, ApiError>({
    queryKey: [...adjustmentsKey, id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/adjustments/{adjustment_id}", {
          params: { path: { adjustment_id: id } },
        }),
      ),
  });
}

function useAdjustmentsChanged() {
  const qc = useQueryClient();
  return (a: Adjustment) => {
    qc.setQueryData([...adjustmentsKey, a.id], a);
    void qc.invalidateQueries({ queryKey: [...adjustmentsKey, "list"] });
    // The month's checklist counts adjustments not posted; posting moves the ledger.
    void qc.invalidateQueries({ queryKey: periodsKey });
    void qc.invalidateQueries({ queryKey: [...financeKey, "entries"] });
    void qc.invalidateQueries({ queryKey: receivablesKey });
    void qc.invalidateQueries({ queryKey: tasksKey });
  };
}

export function useCreateAdjustment() {
  const changed = useAdjustmentsChanged();
  return useMutation<
    Adjustment,
    ApiError,
    { body: Schemas["ManualAdjustmentRequest"]; key: string }
  >({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/finance/adjustments", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useAdjustmentStep() {
  const changed = useAdjustmentsChanged();
  return useMutation<
    Adjustment,
    ApiError,
    {
      id: string;
      step: AdjustmentStep;
      expected_version: number;
      comment?: string | null;
      key: string;
    }
  >({
    mutationFn: ({ id, step, expected_version, comment, key }) =>
      call(
        api.POST("/api/v1/finance/adjustments/{adjustment_id}/{step}", {
          params: { path: { adjustment_id: id, step }, header: { "Idempotency-Key": key } },
          body: { expected_version, comment: comment ?? null },
        }),
      ),
    onSuccess: changed,
  });
}

/** The set-aside statement line an adjustment starts from. */
export function useStatementLine(id: string | undefined) {
  return useQuery<Schemas["StatementFileLineDto"], ApiError>({
    queryKey: [...financeKey, "statement-line", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/statement-lines/{line_id}", {
          params: { path: { line_id: id as string } },
        }),
      ),
    enabled: !!id,
  });
}
