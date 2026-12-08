//! Supplier bill calls (plan `finance` phase 4.2; designs P1, P2). One Idempotency-Key per
//! intent; edits carry the version last read.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { financeKey } from "../api";

export type Bill = Schemas["BillDto"];
export type BillLine = Schemas["BillLineDto"];
export type BillSummary = Schemas["BillSummaryDto"];
export type BillStatus = Schemas["BillStatusDto"];
export type BillMatch = Schemas["BillMatchDto"];
export type LineDecision = Schemas["LineDecisionDto"];
export type BillStep = Schemas["BillStepDto"];
export type UnbilledReceipt = Schemas["UnbilledReceiptDto"];
export type BillLineEdit = Schemas["BillLineEdit"];

const billsKey = [...financeKey, "bills"] as const;

export interface BillFilter {
  supplier_id?: string;
  status?: BillStatus;
  /** `YYYY-MM-DD`: posted bills still owed, due by then. */
  due_by?: string;
  exceptions?: boolean;
  q?: string;
  after?: string;
  limit?: number;
}

export function useBills(filter: BillFilter, enabled = true) {
  return useQuery<Schemas["BillPage"], ApiError>({
    queryKey: [...billsKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/bills", {
          params: {
            query: Object.fromEntries(
              Object.entries(filter).filter(([, v]) => v != null && v !== "" && v !== false),
            ),
          },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useBill(id: string) {
  return useQuery<Bill, ApiError>({
    queryKey: [...billsKey, "one", id],
    queryFn: () =>
      call(api.GET("/api/v1/finance/bills/{bill_id}", { params: { path: { bill_id: id } } })),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useUnbilledReceipts(supplierId: string | null) {
  return useQuery<UnbilledReceipt[], ApiError>({
    queryKey: [...billsKey, "unbilled", supplierId],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/bills/unbilled-receipts", {
          params: { query: { supplier_id: supplierId as string } },
        }),
      ),
    enabled: !!supplierId,
  });
}

function useChanged() {
  const qc = useQueryClient();
  return (bill: Bill) => {
    qc.setQueryData([...billsKey, "one", bill.id], bill);
    void qc.invalidateQueries({ queryKey: billsKey });
    // A posted bill adds an entry to the journals.
    if (bill.status === "posted")
      void qc.invalidateQueries({ queryKey: [...financeKey, "entries"] });
  };
}

export function useCreateBill() {
  const changed = useChanged();
  return useMutation<Bill, ApiError, Schemas["CreateBillRequest"] & { key: string }>({
    mutationFn: ({ key, ...body }) =>
      call(
        api.POST("/api/v1/finance/bills", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useUpdateBill() {
  const changed = useChanged();
  return useMutation<Bill, ApiError, Schemas["UpdateBillRequest"] & { id: string }>({
    mutationFn: ({ id, ...body }) =>
      call(
        api.PATCH("/api/v1/finance/bills/{bill_id}", { params: { path: { bill_id: id } }, body }),
      ),
    onSuccess: changed,
  });
}

export function useStepBill() {
  const changed = useChanged();
  return useMutation<
    Bill,
    ApiError,
    { id: string; step: BillStep; expected_version: number; comment?: string; key: string }
  >({
    mutationFn: ({ id, step, key, expected_version, comment }) =>
      call(
        api.POST("/api/v1/finance/bills/{bill_id}/{step}", {
          params: { path: { bill_id: id, step }, header: { "Idempotency-Key": key } },
          body: { expected_version, comment: comment || null },
        }),
      ),
    onSuccess: changed,
  });
}
