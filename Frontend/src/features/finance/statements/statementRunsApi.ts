//! Statement run calls (finance gaps G2; design F9r).

import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { receivablesKey } from "../api";
import type { Statement } from "./statement";

export type StatementRun = Schemas["StatementRunDto"];
export type RunCustomer = Schemas["StatementRunCustomerDto"];
export type SentVia = NonNullable<RunCustomer["sent_via"]>;

const runsKey = [...receivablesKey, "statement-runs"] as const;

export function useStatementRuns(enabled = true) {
  return useQuery<Schemas["StatementRunList"], ApiError>({
    queryKey: runsKey,
    queryFn: () => call(api.GET("/api/v1/finance/statement-runs")),
    enabled,
  });
}

export function useStatementRun(id: string, enabled = true) {
  return useQuery<StatementRun, ApiError>({
    queryKey: [...runsKey, id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/statement-runs/{run_id}", { params: { path: { run_id: id } } }),
      ),
    enabled,
  });
}

export function useCreateRun() {
  const qc = useQueryClient();
  return useMutation<StatementRun, ApiError, { body: Schemas["StatementRunRequest"]; key: string }>(
    {
      mutationFn: ({ body, key }) =>
        call(
          api.POST("/api/v1/finance/statement-runs", {
            params: { header: { "Idempotency-Key": key } },
            body,
          }),
        ),
      onSuccess: (run) => {
        qc.setQueryData([...runsKey, run.id], run);
        void qc.invalidateQueries({ queryKey: runsKey, exact: true });
      },
    },
  );
}

export function useMarkSent(runId: string) {
  const qc = useQueryClient();
  return useMutation<StatementRun, ApiError, { customerId: string; via: SentVia }>({
    mutationFn: ({ customerId, via }) =>
      call(
        api.POST("/api/v1/finance/statement-runs/{run_id}/customers/{customer_id}/sent", {
          params: { path: { run_id: runId, customer_id: customerId } },
          body: { via },
        }),
      ),
    onSuccess: (run) => {
      qc.setQueryData([...runsKey, run.id], run);
      void qc.invalidateQueries({ queryKey: runsKey, exact: true });
    },
  });
}

/** Every customer's statement in the run, for the printable pack. */
export function useRunStatements(run: StatementRun | undefined) {
  return useQueries({
    queries: (run?.customers ?? []).map((c) => ({
      queryKey: [...receivablesKey, "statement", c.customer_id, run!.period_from, run!.as_of],
      queryFn: () =>
        call(
          api.GET("/api/v1/finance/receivables/customers/{customer_id}/statement", {
            params: {
              path: { customer_id: c.customer_id },
              query: { from: run!.period_from, to: run!.as_of },
            },
          }),
        ) as Promise<Statement>,
      retry: false,
    })),
  });
}
