//! Payment checker and confirmed money calls (plan `finance-revision` F2): the branch phones,
//! their senders, patterns and "not understood" messages; the seller's code check; a
//! customer's available, held and waiting money; the hand check when a phone is down.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";

export type CheckerDevice = Schemas["CheckerDeviceDto"];
export type DeviceApproval = Schemas["DeviceApprovalDto"];
export type Sender = Schemas["SenderDto"];
export type MessagePattern = Schemas["MessagePatternDto"];
export type MessagePatternRequest = Schemas["MessagePatternRequest"];
export type UnreadMessage = Schemas["UnreadMessageDto"];
export type PaymentReceipt = Schemas["PaymentReceiptDto"];
export type CodeCheck = Schemas["CodeCheckDto"];
export type StoppedSeller = Schemas["StoppedSellerDto"];
export type CustomerMoney = Schemas["CustomerMoneyDto"];
export type CustomerCredit = Schemas["CustomerCreditDto"];

const key = ["payment-checker"] as const;

export const ACCOUNT_KIND_LABEL: Record<string, string> = {
  mpesa_till: "M-Pesa till",
  gulf_bank: "Gulf account",
};

export const DEVICE_STATUS_LABEL: Record<CheckerDevice["status"], string> = {
  proposed: "Waiting for the director",
  approved: "Approved: type the code on the phone",
  paired: "Paired",
  cancelled: "Cancelled",
};

export const CONFIRMATION_LABEL: Record<CustomerCredit["confirmation"], string> = {
  cash: "Cash",
  receipt: "Seen by the payment checker",
  statement: "On the statement",
  cheque_cleared: "Cheque cleared",
  hand_checked: "Checked by hand",
  credit: "Credit",
  waiting: "Waiting for confirmation",
};

const has = (me: Me, perm: string) => me.organization_permissions.includes(perm);
const branchesWith = (me: Me, perm: string) =>
  me.branches
    .filter((b) => b.branch.active && b.permissions.includes(perm))
    .map((b) => b.branch)
    .sort((a, b) => Number(b.id === me.working_branch_id) - Number(a.id === me.working_branch_id));

export interface CheckerAccess {
  /** Finance: proposes and cancels phones, keeps senders, patterns and the unread list. */
  manage: boolean;
  /** The director: approves a phone. */
  approve: boolean;
  /** Heads of branch: their branches' phones and stopped sellers. */
  headOf: Array<{ id: string; name: string }>;
  /** Sees the status page at all. */
  read: boolean;
}

export function checkerAccess(me: Me): CheckerAccess {
  const manage = has(me, "finance.payment_checker.manage");
  const approve = has(me, "finance.payment_checker.approve");
  const headOf = branchesWith(me, "finance.payment_accounts.manage").map((b) => ({
    id: b.id,
    name: b.name,
  }));
  return { manage, approve, headOf, read: manage || approve || headOf.length > 0 };
}

/** Branches where the user may match a customer's code (`customers.payment.confirm`). */
export function confirmBranches(me: Me): Array<{ id: string; name: string }> {
  return branchesWith(me, "customers.payment.confirm").map((b) => ({ id: b.id, name: b.name }));
}

/** Whether the user may mark a payment at `branchId` checked by hand. */
export function mayHandCheck(me: Me, branchId: string | null | undefined): boolean {
  if (!branchId) return false;
  return me.branches.some(
    (b) => b.branch.id === branchId && b.permissions.includes("customers.payment.check"),
  );
}

export function useDevices(enabled = true) {
  return useQuery<CheckerDevice[], ApiError>({
    queryKey: [...key, "devices"],
    queryFn: () => call(api.GET("/api/v1/payment-checker/devices")),
    enabled,
    refetchInterval: 60_000,
  });
}

function useInvalidate() {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries({ queryKey: key });
}

export function useProposeDevice() {
  const done = useInvalidate();
  return useMutation<
    CheckerDevice,
    ApiError,
    { body: Schemas["ProposeDeviceRequest"]; idem: string }
  >({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/payment-checker/devices", {
          params: { header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: done,
  });
}

export function useApproveDevice() {
  const done = useInvalidate();
  return useMutation<DeviceApproval, ApiError, { device: CheckerDevice; idem: string }>({
    mutationFn: ({ device, idem }) =>
      call(
        api.POST("/api/v1/payment-checker/devices/{device_id}/approve", {
          params: { path: { device_id: device.id }, header: { "Idempotency-Key": idem } },
          body: { expected_version: device.version },
        }),
      ),
    onSuccess: done,
  });
}

export function useCancelDevice() {
  const done = useInvalidate();
  return useMutation<
    CheckerDevice,
    ApiError,
    { device: CheckerDevice; reason: string; idem: string }
  >({
    mutationFn: ({ device, reason, idem }) =>
      call(
        api.POST("/api/v1/payment-checker/devices/{device_id}/cancel", {
          params: { path: { device_id: device.id }, header: { "Idempotency-Key": idem } },
          body: { expected_version: device.version, reason },
        }),
      ),
    onSuccess: done,
  });
}

export function useSenders(enabled = true) {
  return useQuery<Sender[], ApiError>({
    queryKey: [...key, "senders"],
    queryFn: () => call(api.GET("/api/v1/payment-checker/senders")),
    enabled,
  });
}

export function useWriteSender() {
  const done = useInvalidate();
  return useMutation<Sender[], ApiError, { sender: string; active: boolean; idem: string }>({
    mutationFn: ({ sender, active, idem }) =>
      call(
        api.PUT("/api/v1/payment-checker/senders", {
          params: { header: { "Idempotency-Key": idem } },
          body: { sender, active },
        }),
      ),
    onSuccess: done,
  });
}

export function usePatterns(enabled = true) {
  return useQuery<MessagePattern[], ApiError>({
    queryKey: [...key, "patterns"],
    queryFn: () => call(api.GET("/api/v1/payment-checker/patterns")),
    enabled,
  });
}

export function useCreatePattern() {
  const done = useInvalidate();
  return useMutation<MessagePattern, ApiError, { body: MessagePatternRequest; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/payment-checker/patterns", {
          params: { header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: done,
  });
}

export function useUnread(enabled = true) {
  return useQuery<UnreadMessage[], ApiError>({
    queryKey: [...key, "unread"],
    queryFn: () =>
      call(api.GET("/api/v1/payment-checker/unread", { params: { query: { open_only: true } } })),
    enabled,
  });
}

export function useResolveUnread() {
  const done = useInvalidate();
  return useMutation<UnreadMessage, ApiError, { id: string; note: string; idem: string }>({
    mutationFn: ({ id, note, idem }) =>
      call(
        api.POST("/api/v1/payment-checker/unread/{message_id}/resolve", {
          params: { path: { message_id: id }, header: { "Idempotency-Key": idem } },
          body: { note },
        }),
      ),
    onSuccess: done,
  });
}

export function useStoppedSellers(enabled = true) {
  return useQuery<StoppedSeller[], ApiError>({
    queryKey: [...key, "stopped"],
    queryFn: () => call(api.GET("/api/v1/payment-checker/stopped-sellers")),
    enabled,
  });
}

export function useClearStop() {
  const done = useInvalidate();
  return useMutation<unknown, ApiError, { branchId: string; userId: string; idem: string }>({
    mutationFn: ({ branchId, userId, idem }) =>
      call(
        api.POST("/api/v1/payment-checker/stopped-sellers/clear", {
          params: { header: { "Idempotency-Key": idem } },
          body: { branch_id: branchId, user_id: userId },
        }),
      ),
    onSuccess: done,
  });
}

/** A branch's payments waiting for a customer (sellers never see the codes). */
export function useWaitingReceipts(branchId: string | null) {
  return useQuery<PaymentReceipt[], ApiError>({
    queryKey: [...key, "receipts", branchId],
    queryFn: () =>
      call(
        api.GET("/api/v1/payment-receipts", {
          params: { query: { branch_id: branchId ?? undefined, status: "waiting" } },
        }),
      ),
    enabled: branchId != null,
    refetchInterval: 30_000,
  });
}

export function useCheckCode() {
  const qc = useQueryClient();
  return useMutation<CodeCheck, ApiError, { body: Schemas["CheckCodeRequest"]; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/payment-receipts/check-code", {
          params: { header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: key });
      void qc.invalidateQueries({ queryKey: ["customer-money"] });
    },
  });
}

export function useCustomerMoney(customerId: string, enabled = true) {
  return useQuery<CustomerMoney, ApiError>({
    queryKey: ["customer-money", customerId],
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/{customer_id}/money", {
          params: { path: { customer_id: customerId } },
        }),
      ),
    enabled,
  });
}

export function useHandCheck() {
  const qc = useQueryClient();
  return useMutation<CustomerMoney, ApiError, { paymentId: string; note: string; idem: string }>({
    mutationFn: ({ paymentId, note, idem }) =>
      call(
        api.POST("/api/v1/customer-payments/{payment_id}/hand-check", {
          params: { path: { payment_id: paymentId }, header: { "Idempotency-Key": idem } },
          body: { note },
        }),
      ),
    onSuccess: (money) => {
      qc.setQueryData(["customer-money", money.customer_id], money);
    },
  });
}
