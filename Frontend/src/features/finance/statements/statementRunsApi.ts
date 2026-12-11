//! Statement run calls (finance gaps G2; design F9r).

import { useEffect } from "react";
import {
  type InfiniteData,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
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

/** Every customer's statement in the run, for the printable pack: one page of 50 at a time
 * (never one request per customer), each page retried on failure, the next fetched when the
 * last arrives. */
export function useRunStatements(runId: string, enabled = true) {
  const q = useInfiniteQuery<
    Schemas["StatementRunStatementsDto"],
    ApiError,
    InfiniteData<Schemas["StatementRunStatementsDto"]>,
    readonly unknown[],
    number
  >({
    queryKey: [...runsKey, runId, "statements"],
    initialPageParam: 0,
    queryFn: ({ pageParam }) =>
      call(
        api.GET("/api/v1/finance/statement-runs/{run_id}/statements", {
          params: { path: { run_id: runId }, query: { page: pageParam } },
        }),
      ),
    getNextPageParam: (last) =>
      (last.page + 1) * last.page_size < last.total ? last.page + 1 : undefined,
    retry: 2,
    enabled,
  });
  const { hasNextPage, isFetchingNextPage, fetchNextPage, isError } = q;
  useEffect(() => {
    if (hasNextPage && !isFetchingNextPage && !isError) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, isError, fetchNextPage]);
  const statements: Statement[] = q.data?.pages.flatMap((p) => p.items as Statement[]) ?? [];
  const total = q.data?.pages[0]?.total ?? 0;
  return {
    statements,
    total,
    loading: q.isPending || !!hasNextPage,
    error: q.error,
    retry: () => void (q.data ? fetchNextPage() : q.refetch()),
  };
}
