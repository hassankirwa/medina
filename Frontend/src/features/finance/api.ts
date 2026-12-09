//! Finance calls (plan `finance`, phase 2): journal entries, one entry, reversing it, and the
//! accounts and journals the filters offer. One Idempotency-Key per intent.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import type { Entry, EntryStatus, FinanceAccount, FinanceJournal } from "./finance";

export const financeKey = ["finance"] as const;
/** Statements and receivables ageing: they move whenever a customer posting does. */
export const receivablesKey = [...financeKey, "receivables"] as const;

export interface EntryFilter {
  journal_id?: string;
  status?: EntryStatus;
  /** `YYYY-MM`. */
  period?: string;
  branch_id?: string;
  account_id?: string;
  q?: string;
  after?: string;
  /** 1-200, default 50. */
  limit?: number;
}

export function useEntries(filter: EntryFilter, enabled = true) {
  return useQuery<Schemas["EntryPage"], ApiError>({
    queryKey: [...financeKey, "entries", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/entries", {
          params: {
            query: Object.fromEntries(
              Object.entries(filter).filter(([, v]) => v != null && v !== ""),
            ),
          },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useEntry(id: string, enabled = true) {
  return useQuery<Entry, ApiError>({
    queryKey: [...financeKey, "entry", id],
    queryFn: () =>
      call(api.GET("/api/v1/finance/entries/{entry_id}", { params: { path: { entry_id: id } } })),
    enabled,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useReverseEntry(id: string) {
  const qc = useQueryClient();
  return useMutation<Entry, ApiError, { body: Schemas["ReverseEntryRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/finance/entries/{entry_id}/reverse", {
          params: { path: { entry_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: (reversal) => {
      qc.setQueryData([...financeKey, "entry", reversal.id], reversal);
      void qc.invalidateQueries({ queryKey: financeKey });
    },
  });
}

export function useFinanceAccounts(enabled = true) {
  return useQuery<FinanceAccount[], ApiError>({
    queryKey: [...financeKey, "accounts"],
    queryFn: () => call(api.GET("/api/v1/finance/accounts")),
    enabled,
    staleTime: 5 * 60_000,
  });
}

export function useFinanceJournals(enabled = true) {
  return useQuery<FinanceJournal[], ApiError>({
    queryKey: [...financeKey, "journals"],
    queryFn: () => call(api.GET("/api/v1/finance/journals")),
    enabled,
    staleTime: 5 * 60_000,
  });
}
