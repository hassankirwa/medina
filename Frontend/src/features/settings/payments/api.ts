//! Branch payments calls (plan `finance-revision` F1): each selling branch's own Safaricom till
//! and Gulf account, set by the branch's head or manager.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";
import { effectivePermissions } from "../../me/access";

export type BranchPaymentSetting = Schemas["BranchPaymentAccountSettingDto"];
export type BranchPaymentChange = Schemas["BranchPaymentAccountChangeDto"];

const key = ["branch-payment-accounts"] as const;

/** Finance reads every branch's; a head or manager sees and changes their branches'. */
export function branchPaymentsAccess(me: Me): { read: boolean } {
  const p = effectivePermissions(me);
  const manages =
    p.has("finance.payment_accounts.manage") ||
    me.branches.some((b) => b.permissions.includes("finance.payment_accounts.manage"));
  return {
    read: manages || ["finance.read", "finance.manage", "finance.approve"].some((x) => p.has(x)),
  };
}

export function useBranchPaymentSettings(enabled = true) {
  return useQuery<BranchPaymentSetting[], ApiError>({
    queryKey: key,
    queryFn: () => call(api.GET("/api/v1/settings/branch-payment-accounts")),
    enabled,
  });
}

export function useBranchPaymentHistory(enabled = true) {
  return useQuery<BranchPaymentChange[], ApiError>({
    queryKey: [...key, "history"],
    queryFn: () =>
      call(
        api.GET("/api/v1/settings/branch-payment-accounts/history", {
          params: { query: { limit: 50 } },
        }),
      ),
    enabled,
  });
}

export function useUpdateBranchPayment() {
  const qc = useQueryClient();
  return useMutation<
    BranchPaymentSetting,
    ApiError,
    { branchId: string; kind: string; body: Schemas["UpdateBranchPaymentAccountRequest"] }
  >({
    mutationFn: ({ branchId, kind, body }) =>
      call(
        api.PATCH("/api/v1/settings/branch-payment-accounts/{branch_id}/{kind}", {
          params: { path: { branch_id: branchId, kind } },
          body,
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: key });
      void qc.invalidateQueries({ queryKey: ["finance", "payment-accounts"] });
    },
  });
}
