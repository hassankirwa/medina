//! Customer payment and opening invoice calls (plan `finance` phases 5.1–5.3; designs F5,
//! F5s, F5c, F6). One Idempotency-Key per intent; steps carry the version last read.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { fileNameOf, saveFile } from "../../products/pricingApi";
import { customersKey } from "../../customers/api";
import { financeKey, receivablesKey } from "../api";

export type Payment = Schemas["CustomerPaymentDto"];
export type PaymentMethod = Schemas["CustomerPaymentMethodDto"];
export type PaymentStatus = Schemas["CustomerPaymentStatusDto"];
export type PaymentMatch = Schemas["CustomerPaymentMatchDto"];
export type PaymentCreate = Schemas["CustomerPaymentCreate"];
export type OpenInvoice = Schemas["CustomerOpenInvoiceDto"];
export type CustomerOpen = Schemas["CustomerOpenDto"];
export type OpeningImport = Schemas["OpeningImportDto"];
export type OpeningRow = Schemas["OpeningInvoiceRowDto"];
export type OpeningStatus = Schemas["OpeningImportStatusDto"];
export type OpeningStep = Schemas["OpeningImportStepDto"];

const paymentsKey = [...financeKey, "payments"] as const;
const openKey = [...financeKey, "customer-open"] as const;
const openingKey = [...financeKey, "opening-imports"] as const;

export interface PaymentFilter {
  search?: string;
  method?: PaymentMethod;
  status?: PaymentStatus;
  branch_id?: string;
  customer_id?: string;
  /** `YYYY-MM-DD`, on or after. */
  from?: string;
  /** `YYYY-MM-DD`, on or before. */
  to?: string;
  after?: string;
  limit?: number;
}

export function usePayments(filter: PaymentFilter, enabled = true) {
  return useQuery<Schemas["CustomerPaymentPage"], ApiError>({
    queryKey: [...paymentsKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payments", {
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

export function usePayment(id: string | undefined) {
  return useQuery<Payment, ApiError>({
    queryKey: [...paymentsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payments/{payment_id}", {
          params: { path: { payment_id: id as string } },
        }),
      ),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Payments already recorded with this reference: the live duplicate warning. */
export function usePaymentsByReference(reference: string) {
  const r = reference.trim();
  return useQuery<Payment[], ApiError>({
    queryKey: [...paymentsKey, "by-reference", r.toUpperCase()],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payments/by-reference", {
          params: { query: { reference: r } },
        }),
      ),
    enabled: r.length >= 4,
    staleTime: 30_000,
  });
}

/** What a customer owes, oldest first, and has on account. */
export function useCustomerOpen(customerId: string | null) {
  return useQuery<CustomerOpen, ApiError>({
    queryKey: [...openKey, customerId],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/customers/{customer_id}/open-invoices", {
          params: { path: { customer_id: customerId as string } },
        }),
      ),
    enabled: !!customerId,
  });
}

function useChanged() {
  const qc = useQueryClient();
  return (p: Payment) => {
    qc.setQueryData([...paymentsKey, "one", p.id], p);
    void qc.invalidateQueries({ queryKey: paymentsKey });
    void qc.invalidateQueries({ queryKey: openKey });
    // Recording, re-allocating and reversing post entries and move balances due.
    void qc.invalidateQueries({ queryKey: [...financeKey, "entries"] });
    void qc.invalidateQueries({ queryKey: [...financeKey, "entry"] });
    // Statements, ageing and the customer's credit come from those balances.
    void qc.invalidateQueries({ queryKey: receivablesKey });
    void qc.invalidateQueries({ queryKey: customersKey });
  };
}

export function useRecordPayment() {
  const changed = useChanged();
  return useMutation<Payment, ApiError, { body: PaymentCreate; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/finance/payments", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useReallocatePayment() {
  const changed = useChanged();
  return useMutation<
    Payment,
    ApiError,
    { id: string; body: Schemas["PaymentReallocateRequest"]; key: string }
  >({
    mutationFn: ({ id, body, key }) =>
      call(
        api.POST("/api/v1/finance/payments/{payment_id}/reallocate", {
          params: { path: { payment_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useReversePayment() {
  const changed = useChanged();
  return useMutation<
    Payment,
    ApiError,
    { id: string; body: Schemas["PaymentReverseRequest"]; key: string }
  >({
    mutationFn: ({ id, body, key }) =>
      call(
        api.POST("/api/v1/finance/payments/{payment_id}/reverse", {
          params: { path: { payment_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

// ---- opening invoice files ----

export function useOpeningImports(enabled = true) {
  return useQuery<Schemas["OpeningImportPage"], ApiError>({
    queryKey: [...openingKey, "list"],
    queryFn: () =>
      call(api.GET("/api/v1/finance/opening-imports", { params: { query: { limit: 50 } } })),
    enabled,
  });
}

export function useOpeningImport(id: string | undefined) {
  return useQuery<OpeningImport, ApiError>({
    queryKey: [...openingKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/opening-imports/{import_id}", {
          params: { path: { import_id: id as string } },
        }),
      ),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Reads and checks a file; the answer is the stored check. Nothing is posted yet. */
export function useCheckOpeningImport() {
  const qc = useQueryClient();
  return useMutation<OpeningImport, ApiError, File>({
    mutationFn: (file) =>
      call(
        api.POST("/api/v1/finance/opening-imports", {
          params: { query: { file_name: file.name } },
          // The body is the file's bytes, sent as is.
          body: file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": "application/octet-stream" },
        }),
      ),
    onSuccess: (f) => {
      qc.setQueryData([...openingKey, "one", f.id], f);
      void qc.invalidateQueries({ queryKey: [...openingKey, "list"] });
    },
  });
}

export function useStepOpeningImport() {
  const qc = useQueryClient();
  return useMutation<
    OpeningImport,
    ApiError,
    { id: string; step: OpeningStep; expected_version: number; comment?: string; key: string }
  >({
    mutationFn: ({ id, step, expected_version, comment, key }) =>
      call(
        api.POST("/api/v1/finance/opening-imports/{import_id}/{step}", {
          params: { path: { import_id: id, step }, header: { "Idempotency-Key": key } },
          body: { expected_version, comment: comment?.trim() || null },
        }),
      ),
    onSuccess: (f) => {
      qc.setQueryData([...openingKey, "one", f.id], f);
      void qc.invalidateQueries({ queryKey: [...openingKey, "list"] });
      // Applying posts the invoices.
      if (f.status === "applied") {
        void qc.invalidateQueries({ queryKey: [...financeKey, "entries"] });
        void qc.invalidateQueries({ queryKey: openKey });
        void qc.invalidateQueries({ queryKey: receivablesKey });
        void qc.invalidateQueries({ queryKey: customersKey });
      }
    },
  });
}

export function useDownloadOpeningTemplate() {
  return useMutation<string, ApiError, void>({
    mutationFn: async () => {
      let name = "opening-invoices-template.csv";
      const blob = await call<Blob>(
        api.GET("/api/v1/finance/opening-imports/template", { parseAs: "blob" }).then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}

export type BranchPaymentAccount = Schemas["BranchPaymentAccountDto"];

/** A branch's own M-Pesa till and Gulf account in force (plan `finance-revision` F1). */
export function useBranchPaymentAccounts(branchId: string | null | undefined) {
  return useQuery<BranchPaymentAccount[], ApiError>({
    queryKey: ["finance", "payment-accounts", branchId ?? ""],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/payment-accounts", {
          params: { query: { branch_id: branchId ?? "" } },
        }),
      ),
    enabled: !!branchId,
    staleTime: 60_000,
  });
}
