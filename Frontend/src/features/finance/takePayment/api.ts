//! Take payment and payment on delivery calls (plan `finance-revision` F4): pay an order in
//! one step (balance, M-Pesa codes, cash), undo a receipt, the order's payment status and its
//! releases (hand over before payment, deliver on credit), payments waiting for their order,
//! and finance's same-day list.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";
import { tasksKey } from "../../tasks/api";

export type TakePaymentRequest = Schemas["TakePaymentRequest"];
export type PaymentTaking = Schemas["PaymentTakingDto"];
export type PaymentTakingLine = Schemas["PaymentTakingLineDto"];
export type OrderPayment = Schemas["OrderPaymentDto"];
export type PaymentRelease = Schemas["PaymentReleaseDto"];
export type WaitingPayment = Schemas["WaitingPaymentDto"];
export type Candidate = Schemas["CandidateDto"];
export type ConfirmWaiting = Schemas["ConfirmWaitingDto"];
export type FinanceDay = Schemas["FinanceDayDto"];
export type RunCash = Schemas["RunCashDto"];
export type ReleaseKind = "hand_over_early" | "deliver_on_credit";

/** Error codes of the take payment and payment on delivery calls, in plain words. */
export const PAY_ERROR: Record<string, string> = {
  NOT_ENOUGH: "That isn't enough to pay the order.",
  ORDER_PAID: "This order is already paid.",
  ORDER_CHANGED: "The order changed while you were working. Look again at what is due.",
  MPESA_CODE: "An M-Pesa code wasn't found. Check it with the customer and type it again.",
  MPESA_OTHER_BRANCH:
    "This M-Pesa payment went to another branch's account. Confirm it with Check code first.",
  CODE_USED: "Someone has just used this M-Pesa payment. Look again.",
  CODES_STOPPED:
    "Too many wrong codes today. The head of branch has been told and can let you go on.",
  OVERDUE_INVOICES:
    "The customer has overdue invoices. The head of branch decides whether the balance is used here.",
  NOT_ENOUGH_BALANCE: "The customer doesn't have that much balance free.",
  HOLD_EXPIRED: "The order's 4-hour hold ran out. Confirm the order again first.",
  HANDED_OVER: "Goods of this order have already left, so the payment can't be undone.",
  NOT_PAID: "This customer pays before the goods are handed over.",
  NOT_CASH_TERMS: "This customer buys on account, so there is nothing to release.",
  DRIVER_LEFT: "The driver has already left with this order.",
  RELEASED: "This order has already been released.",
  CUSTOMER_CODE_NEEDED:
    "Several orders are for this amount. Type the last 4 characters of the customer's code.",
  NOT_WAITING: "This payment is no longer waiting: someone has already matched it.",
  SELF_APPROVAL: "Someone else has to do this one.",
};

export const RELEASE_LABEL: Record<string, string> = {
  hand_over_early: "Handed over before payment",
  deliver_on_credit: "Delivered on credit",
};

export const METHOD_LABEL: Record<string, string> = {
  balance: "Customer balance",
  mpesa: "M-Pesa",
  cash: "Cash",
};

const at = (me: Me, perm: string, branchId: string) =>
  me.branches.some((b) => b.branch.id === branchId && b.permissions.includes(perm));

export interface PayAccess {
  /** Take payment and undo it (`finance.counter` at the branch). */
  take: boolean;
  /** M-Pesa codes in the step (`customers.payment.confirm`). */
  codes: boolean;
  /** The customer's balance in the step (`customers.balance.use`). */
  balance: boolean;
  /** Let the order go before payment (`customers.balance.override`, head of branch). */
  release: boolean;
}

export function payAccess(me: Me, branchId: string): PayAccess {
  return {
    take: at(me, "finance.counter", branchId),
    codes: at(me, "customers.payment.confirm", branchId),
    balance: at(me, "customers.balance.use", branchId),
    release: at(me, "customers.balance.override", branchId),
  };
}

const key = ["take-payment"] as const;

function useInvalidate() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: key });
    void qc.invalidateQueries({ queryKey: ["balance-holds"] });
    void qc.invalidateQueries({ queryKey: ["customer-money"] });
    void qc.invalidateQueries({ queryKey: tasksKey });
  };
}

export function useOrderPayment(orderId: string, enabled = true) {
  return useQuery<OrderPayment, ApiError>({
    queryKey: [...key, "payment", orderId],
    queryFn: () =>
      call(
        api.GET("/api/v1/sales-orders/{order_id}/payment", {
          params: { path: { order_id: orderId } },
        }),
      ),
    enabled,
    retry: false,
  });
}

export function useTakings(orderId: string, enabled = true) {
  return useQuery<PaymentTaking[], ApiError>({
    queryKey: [...key, "takings", orderId],
    queryFn: () =>
      call(
        api.GET("/api/v1/sales-orders/{order_id}/payment-takings", {
          params: { path: { order_id: orderId } },
        }),
      ),
    enabled,
    retry: false,
  });
}

export function useTakePayment(orderId: string) {
  const invalidate = useInvalidate();
  return useMutation<PaymentTaking, ApiError, { body: TakePaymentRequest; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/take-payment", {
          params: { path: { order_id: orderId }, header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: invalidate,
  });
}

export function useUndoTaking() {
  const invalidate = useInvalidate();
  return useMutation<
    PaymentTaking,
    ApiError,
    { taking: PaymentTaking; reason: string; idem: string }
  >({
    mutationFn: ({ taking, reason, idem }) =>
      call(
        api.POST("/api/v1/payment-takings/{id}/undo", {
          params: { path: { id: taking.id }, header: { "Idempotency-Key": idem } },
          body: { expected_version: taking.version, reason },
        }),
      ),
    onSuccess: invalidate,
  });
}

export function useReleaseOrder(orderId: string) {
  const invalidate = useInvalidate();
  return useMutation<PaymentRelease, ApiError, { kind: ReleaseKind; reason: string }>({
    mutationFn: (body) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/payment-releases", {
          params: { path: { order_id: orderId } },
          body,
        }),
      ),
    onSuccess: invalidate,
  });
}

export function useWaitingPayments() {
  return useQuery<WaitingPayment[], ApiError>({
    queryKey: [...key, "waiting"],
    queryFn: () => call(api.GET("/api/v1/payments/waiting")),
    refetchInterval: 10_000,
  });
}

export function useConfirmWaiting() {
  const invalidate = useInvalidate();
  return useMutation<
    ConfirmWaiting,
    ApiError,
    { receiptId: string; orderId: string; codeEnd?: string; idem: string }
  >({
    mutationFn: ({ receiptId, orderId, codeEnd, idem }) =>
      call(
        api.POST("/api/v1/payments/waiting/{receipt_id}/confirm", {
          params: { path: { receipt_id: receiptId }, header: { "Idempotency-Key": idem } },
          body: { order_id: orderId, customer_code_end: codeEnd?.trim() || null },
        }),
      ),
    onSuccess: invalidate,
  });
}

export function useFinanceDay(date: string | undefined) {
  return useQuery<FinanceDay, ApiError>({
    queryKey: [...key, "day", date ?? "today"],
    queryFn: () => call(api.GET("/api/v1/finance/day", { params: { query: { date } } })),
  });
}

/** What the counter form adds up to: the due, what is paid, the change and what is left. */
export function paySums(
  due: string,
  parts: { balance: string; mpesa: string[]; cash: string },
): { paid: number; change: number; left: number } {
  const n = (v: string) => Math.round((Number(v.replace(/,/g, "")) || 0) * 100);
  const owed = n(due);
  const before = n(parts.balance) + parts.mpesa.reduce((t, a) => t + n(a), 0);
  const cash = n(parts.cash);
  const paid = before + cash;
  const change = cash > 0 ? Math.max(0, Math.min(cash, paid - owed)) : 0;
  return { paid: paid / 100, change: change / 100, left: Math.max(0, owed - paid) / 100 };
}

/** KES with 2 places, for a number. */
export const kes = (v: number) => v.toFixed(2);
