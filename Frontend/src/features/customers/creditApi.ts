//! Customer credit calls (plan `sales-customers` phase 2): limit requests (raise, list, read,
//! approve, reject, withdraw with `expected_version`), balances (record by hand, history),
//! the credit control list, balance uploads (check a file's bytes, apply once, runs,
//! template) and limit requests raised from a customer import. One Idempotency-Key per
//! intent on every create.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { fileNameOf, saveFile } from "../products/pricingApi";
import { customersKey } from "./api";
import type { LimitRequestStatus } from "./credit";

export type LimitRequest = Schemas["CreditLimitRequestDto"];
export type CustomerBalance = Schemas["CustomerBalanceDto"];
export type CreditControlRow = Schemas["CreditControlRowDto"];
export type BalanceUpload = Schemas["BalanceUploadDto"];
export type BalanceUploadRow = Schemas["BalanceUploadRowDto"];
export type ImportLimits = Schemas["ImportLimitsDto"];

const creditKey = [...customersKey, "credit"] as const;
const requestsKey = [...creditKey, "requests"] as const;
const uploadsKey = [...creditKey, "uploads"] as const;

/** After a limit or balance changes: every customer read and credit list is stale. */
function useCreditChanged() {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries({ queryKey: customersKey });
}

// ------------------------------------------------------------------- limit requests

export function useLimitRequests(
  filter: { status?: LimitRequestStatus; customer_id?: string },
  enabled = true,
) {
  return useQuery<Schemas["CreditLimitRequestPage"], ApiError>({
    queryKey: [...requestsKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/credit-limit-requests", {
          params: {
            query: {
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.customer_id ? { customer_id: filter.customer_id } : {}),
              limit: 100,
            },
          },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useLimitRequest(id: string) {
  return useQuery<LimitRequest, ApiError>({
    queryKey: [...requestsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/credit-limit-requests/{request_id}", {
          params: { path: { request_id: id } },
        }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useRequestLimit(customerId: string) {
  const changed = useCreditChanged();
  return useMutation<
    LimitRequest,
    ApiError,
    { body: Schemas["CreditLimitRequestCreate"]; key: string }
  >({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/customers/{customer_id}/credit-limit-requests", {
          params: { path: { customer_id: customerId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export type Decision = "approve" | "reject" | "withdraw";

export function useDecideLimit(id: string) {
  const qc = useQueryClient();
  const changed = useCreditChanged();
  return useMutation<
    LimitRequest,
    ApiError,
    { decision: Decision; body: Schemas["CreditLimitDecisionRequest"] }
  >({
    mutationFn: ({ decision, body }) => {
      const params = { params: { path: { request_id: id } }, body };
      if (decision === "approve")
        return call(api.POST("/api/v1/credit-limit-requests/{request_id}/approve", params));
      if (decision === "reject")
        return call(api.POST("/api/v1/credit-limit-requests/{request_id}/reject", params));
      return call(api.POST("/api/v1/credit-limit-requests/{request_id}/withdraw", params));
    },
    onSuccess: (r) => {
      qc.setQueryData([...requestsKey, "one", r.id], r);
      changed();
    },
  });
}

// ------------------------------------------------------------------- balances

export function useBalances(customerId: string, enabled: boolean) {
  return useQuery<Schemas["CustomerBalancePage"], ApiError>({
    queryKey: [...creditKey, "balances", customerId],
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/{customer_id}/balances", {
          params: { path: { customer_id: customerId }, query: { limit: 50 } },
        }),
      ),
    enabled,
  });
}

export function useRecordBalance(customerId: string) {
  const changed = useCreditChanged();
  return useMutation<
    CustomerBalance,
    ApiError,
    { body: Schemas["CustomerBalanceRequest"]; key: string }
  >({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/customers/{customer_id}/balances", {
          params: { path: { customer_id: customerId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

// ------------------------------------------------------------------- credit control

export interface CreditControlFilter {
  branch_id?: string;
  status?: Schemas["CustomerStatusDto"];
  over_limit?: boolean;
  overdue_30_plus?: boolean;
}

export function useCreditControl(filter: CreditControlFilter) {
  return useQuery<Schemas["CreditControlPage"], ApiError>({
    queryKey: [...creditKey, "control", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/credit", {
          params: {
            query: {
              ...(filter.branch_id ? { branch_id: filter.branch_id } : {}),
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.over_limit ? { over_limit: true } : {}),
              ...(filter.overdue_30_plus ? { overdue_30_plus: true } : {}),
              limit: 200,
            },
          },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

// ------------------------------------------------------------------- balance uploads

export function useBalanceUploads() {
  return useQuery<Schemas["BalanceUploadPage"], ApiError>({
    queryKey: [...uploadsKey, "list"],
    queryFn: () => call(api.GET("/api/v1/balance-uploads", { params: { query: { limit: 50 } } })),
  });
}

export function useBalanceUpload(id: string | undefined) {
  return useQuery<BalanceUpload, ApiError>({
    queryKey: [...uploadsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/balance-uploads/{upload_id}", {
          params: { path: { upload_id: id ?? "" } },
        }),
      ),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Reads and checks a file; the answer is the stored run. Nothing is recorded yet. */
export function useCheckBalanceUpload() {
  const qc = useQueryClient();
  return useMutation<BalanceUpload, ApiError, File>({
    mutationFn: (file) =>
      call(
        api.POST("/api/v1/balance-uploads", {
          params: { query: { file_name: file.name } },
          // The body is the file's bytes, sent as is.
          body: file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": "application/octet-stream" },
        }),
      ),
    onSuccess: (run) => {
      qc.setQueryData([...uploadsKey, "one", run.id], run);
      void qc.invalidateQueries({ queryKey: [...uploadsKey, "list"] });
    },
  });
}

export function useApplyBalanceUpload() {
  const qc = useQueryClient();
  return useMutation<BalanceUpload, ApiError, { id: string; key: string }>({
    mutationFn: ({ id, key }) =>
      call(
        api.POST("/api/v1/balance-uploads/{upload_id}/apply", {
          params: { path: { upload_id: id }, header: { "Idempotency-Key": key } },
        }),
      ),
    onSuccess: (run) => {
      qc.setQueryData([...uploadsKey, "one", run.id], run);
      void qc.invalidateQueries({ queryKey: customersKey });
    },
  });
}

export function useDownloadBalanceTemplate() {
  return useMutation<string, ApiError, void>({
    mutationFn: async () => {
      let name = "customer-balances-template.csv";
      const blob = await call<Blob>(
        api.GET("/api/v1/balance-uploads/template", { parseAs: "blob" }).then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}

// ------------------------------------------------------------------- from an import

export function useRaiseImportLimits(importId: string) {
  const changed = useCreditChanged();
  return useMutation<ImportLimits, ApiError, void>({
    mutationFn: () =>
      call(
        api.POST("/api/v1/customer-imports/{import_id}/limit-requests", {
          params: { path: { import_id: importId } },
        }),
      ),
    onSuccess: changed,
  });
}
