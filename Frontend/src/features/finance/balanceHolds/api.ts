//! Balance hold calls (plan `finance-revision` F3): an order's money and its holds; "Use
//! balance" on an order or an unpaid invoice; confirm or release a hold; the holds list and
//! finance's "Balances used at another branch" report.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";
import { tasksKey } from "../../tasks/api";

export type BalanceHold = Schemas["BalanceHoldDto"];
export type OrderBalance = Schemas["OrderBalanceDto"];
export type UseBalanceRequest = Schemas["UseBalanceRequest"];
export type CrossBranchUse = Schemas["CrossBranchUseDto"];
export type CustomerMoney = Schemas["CustomerMoneyDto"];
export type HoldStatus = BalanceHold["status"];

export const HOLD_STATUS_LABEL: Record<HoldStatus, string> = {
  awaiting_approval: "Waiting for confirmation",
  held: "Held for the order",
  applied: "Used on the invoice",
  released: "Given back",
};

/** Error codes of the balance hold calls, in plain words. */
export const HOLD_ERROR: Record<string, string> = {
  NOT_ENOUGH_BALANCE: "The customer doesn't have that much confirmed money free.",
  BALANCE_TAKEN: "Someone else has just used this money. Look again at what is available.",
  HOLD_TOO_LARGE: "That's more than the order still has to pay.",
  HOLD_EXPIRED: "The order's 4-hour hold ran out. Confirm the order again first.",
  NEEDS_BALANCE_APPROVER:
    "Part of this money was received at another branch. A Balance approver here uses it, or use it on an order.",
  BALANCE_HELD: "This money is held for an order. Release the hold first, with a reason.",
  SELF_APPROVAL: "Someone else has to confirm this one.",
};

const branchHas = (me: Me, perm: string, branchId: string) =>
  me.branches.some((b) => b.branch.id === branchId && b.permissions.includes(perm));

export interface HoldAccess {
  /** Use balance on an order or invoice of the branch. */
  use: boolean;
  /** Confirm money from another branch here (Balance approver). */
  approve: boolean;
  /** Allow a hold while the customer has overdue invoices (never one's own). */
  override: boolean;
  /** Release a hold here: staff at the branch or finance. */
  release: boolean;
}

export function holdAccess(me: Me, branchId: string): HoldAccess {
  const use = branchHas(me, "customers.balance.use", branchId);
  const approve = branchHas(me, "customers.balance.approve", branchId);
  const override = branchHas(me, "customers.balance.override", branchId);
  const finance = me.organization_permissions.includes("finance.manage");
  return { use, approve, override, release: use || approve || override || finance };
}

/** Whether this user may confirm this waiting hold. */
export function mayConfirm(me: Me, hold: BalanceHold): boolean {
  if (hold.status !== "awaiting_approval") return false;
  const a = holdAccess(me, hold.selling_branch_id);
  const own = hold.requested_by_id === me.user_id;
  if (hold.overdue && (!a.override || own)) return false;
  if (hold.cross_branch && !a.approve) return false;
  return true;
}

const key = ["balance-holds"] as const;

export function useOrderBalance(orderId: string, enabled = true) {
  return useQuery<OrderBalance, ApiError>({
    queryKey: [...key, "order", orderId],
    queryFn: () =>
      call(
        api.GET("/api/v1/sales-orders/{order_id}/balance", {
          params: { path: { order_id: orderId } },
        }),
      ),
    enabled,
  });
}

function useInvalidate() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: key });
    void qc.invalidateQueries({ queryKey: ["customer-money"] });
    void qc.invalidateQueries({ queryKey: tasksKey });
  };
}

export function useUseBalance(orderId: string) {
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  return useMutation<OrderBalance, ApiError, { body: UseBalanceRequest; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/balance-holds", {
          params: { path: { order_id: orderId }, header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: (b) => {
      qc.setQueryData([...key, "order", orderId], b);
      invalidate();
    },
  });
}

export function useHold(holdId: string) {
  return useQuery<BalanceHold, ApiError>({
    queryKey: [...key, "one", holdId],
    queryFn: () =>
      call(
        api.GET("/api/v1/balance-holds/{hold_id}", {
          params: { path: { hold_id: holdId } },
        }),
      ),
  });
}

export function useHolds(query: { customer_id?: string; order_id?: string }, enabled = true) {
  return useQuery<BalanceHold[], ApiError>({
    queryKey: [...key, "list", query],
    queryFn: () => call(api.GET("/api/v1/balance-holds", { params: { query } })),
    enabled,
  });
}

export function useConfirmHold() {
  const invalidate = useInvalidate();
  return useMutation<BalanceHold, ApiError, { hold: BalanceHold; idem: string }>({
    mutationFn: ({ hold, idem }) =>
      call(
        api.POST("/api/v1/balance-holds/{hold_id}/confirm", {
          params: { path: { hold_id: hold.id }, header: { "Idempotency-Key": idem } },
          body: { expected_version: hold.version },
        }),
      ),
    onSuccess: invalidate,
  });
}

export function useReleaseHold() {
  const invalidate = useInvalidate();
  return useMutation<BalanceHold, ApiError, { hold: BalanceHold; reason: string; idem: string }>({
    mutationFn: ({ hold, reason, idem }) =>
      call(
        api.POST("/api/v1/balance-holds/{hold_id}/release", {
          params: { path: { hold_id: hold.id }, header: { "Idempotency-Key": idem } },
          body: { expected_version: hold.version, reason },
        }),
      ),
    onSuccess: invalidate,
  });
}
