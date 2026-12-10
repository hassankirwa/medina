//! Payment run and payables calls (plan `finance` phase 4.4; designs P3, P3p, P4). One
//! Idempotency-Key per intent; steps carry the version last read.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { fileNameOf, saveFile } from "../../products/pricingApi";
import { financeKey } from "../api";
import { tasksKey } from "../../tasks/api";

export type PaymentRun = Schemas["PaymentRunDto"];
export type RunSummary = Schemas["RunSummaryDto"];
export type RunSupplier = Schemas["RunSupplierDto"];
export type RunStatus = Schemas["RunStatusDto"];
export type RunStep = Schemas["RunStepDto"];
export type PayableBill = Schemas["PayableBillDto"];
export type Ageing = Schemas["SupplierAgeingDto"];
export type AgeingRow = Schemas["SupplierAgeingRowDto"];
export type StatementCheck = Schemas["SupplierStatementCheckDto"];
export type OpenItem = Schemas["SupplierOpenItemDto"];

const runsKey = [...financeKey, "payment-runs"] as const;
const payablesKey = [...financeKey, "payables"] as const;

export function useRuns(filter: { status?: RunStatus; after?: string }, enabled = true) {
  return useQuery<Schemas["RunPage"], ApiError>({
    queryKey: [...runsKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payment-runs", {
          params: { query: { status: filter.status, after: filter.after } },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useRun(id: string) {
  return useQuery<PaymentRun, ApiError>({
    queryKey: [...runsKey, "one", id],
    queryFn: () =>
      call(api.GET("/api/v1/finance/payment-runs/{run_id}", { params: { path: { run_id: id } } })),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Posted bills still owed and on no open run, due by `dueBy`. */
export function usePayableBills(dueBy: string, enabled = true) {
  return useQuery<PayableBill[], ApiError>({
    queryKey: [...runsKey, "payable", dueBy],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payment-runs/payable-bills", {
          params: { query: { due_by: dueBy } },
        }),
      ),
    enabled: enabled && /^\d{4}-\d{2}-\d{2}$/.test(dueBy),
    placeholderData: keepPreviousData,
  });
}

function useChanged() {
  const qc = useQueryClient();
  return (run: PaymentRun) => {
    qc.setQueryData([...runsKey, "one", run.id], run);
    void qc.invalidateQueries({ queryKey: runsKey });
    void qc.invalidateQueries({ queryKey: payablesKey });
    void qc.invalidateQueries({ queryKey: tasksKey });
    // Paying posts entries and settles bills.
    if (run.status === "paid") {
      void qc.invalidateQueries({ queryKey: [...financeKey, "entries"] });
      void qc.invalidateQueries({ queryKey: [...financeKey, "bills"] });
    }
  };
}

export function useProposeRun() {
  const changed = useChanged();
  return useMutation<PaymentRun, ApiError, Schemas["CreateRunRequest"] & { key: string }>({
    mutationFn: ({ key, ...body }) =>
      call(
        api.POST("/api/v1/finance/payment-runs", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export interface StepRun {
  id: string;
  step: RunStep;
  expected_version: number;
  comment?: string;
  references?: Schemas["PaymentReferenceDto"][];
  key: string;
}

export function useStepRun() {
  const changed = useChanged();
  return useMutation<PaymentRun, ApiError, StepRun>({
    mutationFn: ({ id, step, key, expected_version, comment, references }) =>
      call(
        api.POST("/api/v1/finance/payment-runs/{run_id}/{step}", {
          params: { path: { run_id: id, step }, header: { "Idempotency-Key": key } },
          body: {
            expected_version,
            comment: comment || null,
            references: references?.length ? references : null,
          },
        }),
      ),
    onSuccess: changed,
  });
}

/** The supplier's remittance advice as a PDF, saved by the browser. */
export function useDownloadRemittance() {
  return useMutation<string, ApiError, { runId: string; supplierId: string; fallback: string }>({
    mutationFn: async ({ runId, supplierId, fallback }) => {
      let name = fallback;
      const blob = await call<Blob>(
        api
          .GET("/api/v1/finance/payment-runs/{run_id}/suppliers/{supplier_id}/remittance", {
            params: { path: { run_id: runId, supplier_id: supplierId } },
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

export function useAgeing(asOf: string, enabled = true) {
  return useQuery<Ageing, ApiError>({
    queryKey: [...payablesKey, "ageing", asOf],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payables/ageing", {
          params: { query: { as_of: asOf || undefined } },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useStatementCheck(supplierId: string | null, statementBalance: string) {
  return useQuery<StatementCheck, ApiError>({
    queryKey: [...payablesKey, "statement", supplierId, statementBalance],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payables/suppliers/{supplier_id}/statement-check", {
          params: {
            path: { supplier_id: supplierId as string },
            query: { statement_balance: statementBalance || undefined },
          },
        }),
      ),
    enabled: !!supplierId,
    retry: false,
  });
}
