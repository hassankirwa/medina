//! Statement and receivables ageing calls (plan `finance` phase 5.4; designs F9, F9a, F10).
//! Read only: both come from posted entries.

import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { receivablesKey } from "../api";
import type { Statement } from "./statement";

export function useStatement(
  customerId: string | null | undefined,
  from: string,
  to: string,
  enabled = true,
) {
  return useQuery<Statement, ApiError>({
    queryKey: [...receivablesKey, "statement", customerId, from, to],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/receivables/customers/{customer_id}/statement", {
          params: { path: { customer_id: customerId as string }, query: { from, to } },
        }),
      ),
    enabled: enabled && !!customerId,
    placeholderData: keepPreviousData,
    retry: false,
  });
}

export function useReceivablesAgeing(branchId: string | undefined, enabled = true) {
  return useQuery<Schemas["ReceivablesAgeingDto"], ApiError>({
    queryKey: [...receivablesKey, "ageing", branchId ?? null],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/receivables/ageing", {
          params: { query: { branch_id: branchId } },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}
