//! Refund calls and rules (plan `finance-revision` section 8, F6): what a refund's state means,
//! which steps the signed-in person may take, and the customer's saved numbers and accounts.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";
import { financeKey } from "../api";

export type Refund = Schemas["RefundDto"];
export type RefundStatus = Schemas["RefundStatusDto"];
export type RefundMethod = Schemas["RefundMethodDto"];
export type RefundAccount = Schemas["RefundAccountDto"];
export type RefundLine = Schemas["RefundStatementLineDto"];
export type RefundOptions = Schemas["RefundOptionsDto"];
export type RefundSource = Schemas["RefundSourceDto"];
export type RefundPage = Schemas["RefundPage"];

/** Error codes of these calls, in plain words. */
export const REFUND_ERROR: Record<string, string> = {
  NOT_CONFIRMED: "This payment isn't confirmed yet. Only confirmed money is refunded.",
  BALANCE_HELD: "Some of this money is held for an order or another refund, so it can't go back.",
  NOT_REFUNDABLE: "That's more than can be refunded of this payment.",
  BALANCE_TAKEN: "Someone else has just used this money. Look again at what is left.",
  ACCOUNT_NOT_CHECKED:
    "Nobody has checked this number or account yet. Someone other than who saved it confirms it with the customer first.",
  ACCOUNT_SAVED: "This number or account is already saved for the customer.",
  NO_BRANCH_ACCOUNT: "The branch has no active account to send this from.",
  OVER_CASH_LIMIT:
    "This is over the head of branch's limit for cash refunds today. Finance prepares it and the director approves.",
  REFERENCE_USED: "This code or reference is already recorded on another refund.",
  REFUND_ON_STATEMENT: "It is matched to a statement line. Undo that match first.",
  LINE_DOES_NOT_FIT: "That statement line isn't open any more, or doesn't fit this refund.",
  SELF_APPROVAL: "Someone else has to do this step: you took an earlier one.",
  DAY_CLOSED: "The branch's cash is already closed for that day.",
  PERIOD_CLOSED: "That month is closed.",
  VERSION_CONFLICT: "This changed since you opened it. Reload to see the latest.",
  INVALID_STATE: "This changed since you opened it. Reload to see the latest.",
  FORBIDDEN: "Your roles don't allow this.",
  NOT_FOUND: "This refund doesn't exist, or it's at a branch you don't reach.",
};

export const REFUND_STATUS: Record<RefundStatus, { label: string; tone: string }> = {
  requested: { label: "Asked for", tone: "bg-warning-50 text-warning" },
  prepared: { label: "Waiting for the director", tone: "bg-warning-50 text-warning" },
  approved: { label: "Approved, not sent", tone: "bg-info-50 text-brand-700" },
  paid: { label: "Refunded", tone: "bg-success-50 text-success" },
  rejected: { label: "Refused", tone: "bg-line text-ink-subtle" },
  withdrawn: { label: "Withdrawn", tone: "bg-line text-ink-subtle" },
  returned: { label: "Came back", tone: "bg-danger-50 text-danger" },
};

export const REFUND_STATUSES = Object.keys(REFUND_STATUS) as RefundStatus[];

export function isRefundStatus(v: unknown): v is RefundStatus {
  return typeof v === "string" && (REFUND_STATUSES as string[]).includes(v);
}

export const REFUND_METHOD: Record<RefundMethod, string> = {
  mpesa: "M-Pesa",
  bank: "Bank",
  cash: "Cash",
};

export const accountText = (a: RefundAccount) =>
  [a.bank_name, a.number, a.holder_name].filter(Boolean).join(" · ");

const at = (me: Me, perm: string, branch?: string | null) =>
  me.branches.some(
    (b) => (branch == null || b.branch.id === branch) && b.permissions.includes(perm),
  );

export interface RefundAccess {
  /** Ask for a refund, and save a customer's number or account. */
  request: boolean;
  /** Prepare, send and match refunds: finance. */
  manage: boolean;
  /** Approve a prepared refund: the director. */
  approve: boolean;
  /** Sees refunds at all. */
  read: boolean;
}

export function refundAccess(me: Me): RefundAccess {
  const org = new Set(me.organization_permissions);
  const manage = org.has("finance.manage");
  const approve = org.has("finance.approve");
  const request = at(me, "finance.refund.request");
  return {
    request,
    manage,
    approve,
    read:
      manage ||
      approve ||
      org.has("finance.read") ||
      request ||
      at(me, "finance.refund.approve_cash") ||
      at(me, "finance.counter"),
  };
}

export const mayRequestAt = (me: Me, branch: string | null | undefined) =>
  !!branch && at(me, "finance.refund.request", branch);

export interface RefundSteps {
  prepare: boolean;
  approve: boolean;
  /** The step is theirs by role, but they asked for or prepared it. */
  ownStep: boolean;
  reject: boolean;
  withdraw: boolean;
  send: boolean;
  giveBack: boolean;
  match: boolean;
}

/** The steps the API lets this person take on the refund now. */
export function refundSteps(me: Me, r: Refund): RefundSteps {
  const { manage, approve } = refundAccess(me);
  const small = r.small_cash && !r.prepared_by_id;
  const smallHere = small && at(me, "finance.refund.approve_cash", r.branch_id);
  const open = r.status === "requested" || r.status === "prepared" || r.status === "approved";
  const own = r.requested_by_id === me.user_id || r.prepared_by_id === me.user_id;
  const decides = (r.status === "requested" && smallHere) || (r.status === "prepared" && approve);
  return {
    prepare: r.status === "requested" && manage,
    approve: decides && !own,
    ownStep: decides && own,
    reject: open && (manage || approve || smallHere),
    withdraw: open && r.requested_by_id === me.user_id,
    send:
      r.status === "approved" &&
      (r.method === "cash" ? at(me, "finance.counter", r.branch_id) : manage),
    giveBack: r.status === "paid" && manage && !r.line,
    match: r.status === "paid" && manage,
  };
}

/** Who acts next, for someone who can't. */
export function waitingFor(r: Refund): string | null {
  if (r.status === "requested")
    return r.small_cash && !r.prepared_by_id
      ? "Waiting for the head of branch to approve it."
      : "Waiting for finance to prepare it.";
  if (r.status === "prepared") return "Waiting for the director to approve it.";
  if (r.status === "approved")
    return r.method === "cash"
      ? `Waiting for the counter at ${r.branch_name} to hand over the cash.`
      : "Waiting for finance to send it.";
  return null;
}

export const refundsKey = [...financeKey, "refunds"] as const;

const header = (idem: string) => ({ "Idempotency-Key": idem });

/** A refund changes the customer's money, statements and tasks: everything is read again. */
function useDone() {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries();
}

export interface RefundsFilter {
  customer_id?: string;
  payment_id?: string;
  status?: RefundStatus;
  open?: boolean;
  after?: string;
  limit?: number;
}

export function useRefunds(filter: RefundsFilter, enabled = true) {
  return useQuery<RefundPage, ApiError>({
    queryKey: [...refundsKey, "list", filter],
    queryFn: () => call(api.GET("/api/v1/finance/refunds", { params: { query: filter } })),
    enabled,
  });
}

export function useRefund(id: string) {
  return useQuery<Refund, ApiError>({
    queryKey: [...refundsKey, "one", id],
    queryFn: () => call(api.GET("/api/v1/finance/refunds/{id}", { params: { path: { id } } })),
  });
}

export function useRefundOptions(customerId: string | undefined) {
  return useQuery<RefundOptions, ApiError>({
    queryKey: [...refundsKey, "options", customerId],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/refunds/options", {
          params: { query: { customer_id: customerId! } },
        }),
      ),
    enabled: !!customerId,
  });
}

export function useAskRefund() {
  const done = useDone();
  return useMutation<Refund, ApiError, { body: Schemas["CreateRefundRequest"]; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(api.POST("/api/v1/finance/refunds", { params: { header: header(idem) }, body })),
    onSuccess: done,
  });
}

type Rest<T> = Omit<T, "expected_version">;

export type RefundMove =
  | ({ step: "prepare" } & Rest<Schemas["PrepareRefundRequest"]>)
  | ({ step: "approve" } & Rest<Schemas["ApproveRefundRequest"]>)
  | { step: "reject" | "withdraw" | "unmatch"; reason: string }
  | ({ step: "send" } & Rest<Schemas["SendRefundRequest"]>)
  | ({ step: "return" } & Rest<Schemas["ReturnRefundRequest"]>)
  | { step: "match"; line: RefundLine };

function moveRefund(r: Refund, move: RefundMove, idem: string): Promise<Refund> {
  const params = { path: { id: r.id }, header: header(idem) };
  const expected_version = r.version;
  switch (move.step) {
    case "prepare": {
      const { refund_account_id, journal_id, note } = move;
      const body = { expected_version, refund_account_id, journal_id, note };
      return call(api.POST("/api/v1/finance/refunds/{id}/prepare", { params, body }));
    }
    case "approve": {
      const body = { expected_version, note: move.note };
      return call(api.POST("/api/v1/finance/refunds/{id}/approve", { params, body }));
    }
    case "reject": {
      const body = { expected_version, reason: move.reason };
      return call(api.POST("/api/v1/finance/refunds/{id}/reject", { params, body }));
    }
    case "withdraw": {
      const body = { expected_version, reason: move.reason };
      return call(api.POST("/api/v1/finance/refunds/{id}/withdraw", { params, body }));
    }
    case "unmatch": {
      const body = { expected_version, reason: move.reason };
      return call(api.POST("/api/v1/finance/refunds/{id}/unmatch", { params, body }));
    }
    case "send": {
      const { reference, day, charge, received_by } = move;
      const body = { expected_version, reference, day, charge, received_by };
      return call(api.POST("/api/v1/finance/refunds/{id}/send", { params, body }));
    }
    case "return": {
      const body = { expected_version, day: move.day, reason: move.reason };
      return call(api.POST("/api/v1/finance/refunds/{id}/return", { params, body }));
    }
    case "match": {
      const body = {
        expected_version,
        line_id: move.line.line_id,
        line_version: move.line.line_version,
      };
      return call(api.POST("/api/v1/finance/refunds/{id}/match", { params, body }));
    }
  }
}

export function useMoveRefund() {
  const done = useDone();
  return useMutation<Refund, ApiError, { refund: Refund; move: RefundMove; idem: string }>({
    mutationFn: ({ refund, move, idem }) => moveRefund(refund, move, idem),
    onSuccess: done,
  });
}

export function useRefundAccounts(customerId: string, enabled = true) {
  return useQuery<RefundAccount[], ApiError>({
    queryKey: [...refundsKey, "accounts", customerId],
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/{customer_id}/refund-accounts", {
          params: { path: { customer_id: customerId } },
        }),
      ),
    enabled,
  });
}

export function useAddRefundAccount(customerId: string) {
  const done = useDone();
  return useMutation<
    RefundAccount,
    ApiError,
    { body: Schemas["AddRefundAccountRequest"]; idem: string }
  >({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/customers/{customer_id}/refund-accounts", {
          params: { path: { customer_id: customerId }, header: header(idem) },
          body,
        }),
      ),
    onSuccess: done,
  });
}

export function useSettleRefundAccount() {
  const done = useDone();
  return useMutation<
    RefundAccount,
    ApiError,
    { account: RefundAccount; step: "check" | "retire"; text: string; idem: string }
  >({
    mutationFn: ({ account, step, text, idem }) => {
      const params = { path: { id: account.id }, header: header(idem) };
      const expected_version = account.version;
      return step === "check"
        ? call(
            api.POST("/api/v1/finance/refund-accounts/{id}/check", {
              params,
              body: { expected_version, note: text },
            }),
          )
        : call(
            api.POST("/api/v1/finance/refund-accounts/{id}/retire", {
              params,
              body: { expected_version, reason: text },
            }),
          );
    },
    onSuccess: done,
  });
}
