//! Daily closing calls (plan `finance-revision` F5): a branch's day (blind count, notes,
//! close, reopen), finance's page of every branch with its open items, money moved between
//! Medina's own accounts, and the statements' closing balances.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../../api/client";
import { financeKey } from "../api";

export type DayView = Schemas["BranchDayViewDto"];
export type BranchDay = Schemas["BranchDayDto"];
export type AccountDay = Schemas["AccountDayDto"];
export type Reconciliation = Schemas["DailyReconciliationDto"];
export type OpenItem = Schemas["ReconciliationItemDto"];
export type MoneyTransfer = Schemas["MoneyTransferDto"];
export type TransferLine = Schemas["MoneyTransferLineDto"];
export type StatementBalance = Schemas["StatementBalanceDto"];

/** Error codes of these calls, in plain words. */
export const DAY_ERROR: Record<string, string> = {
  NOT_COUNTED: "Count the cash first.",
  EARLIER_DAY_OPEN: "An earlier day isn't closed yet. Close days in order.",
  CASH_MOVED: "Cash was taken or banked after the count. Count it again.",
  DIFFERENCE_REASON: "Say why the cash is different first.",
  SAME_PERSON: "You counted this cash, so someone else has to approve the difference.",
  TILL_DIFFERS: "M-Pesa in Medina isn't what the till shows. Explain it first.",
  TILL_NOT_COMPARED: "Enter what the till's phone shows, or explain why you can't.",
  GULF_DIFFERS: "Gulf payments in Medina aren't what the statement shows. Explain it first.",
  DAY_CLOSED: "The branch's cash is already closed for that day. The head of branch can reopen it.",
  LATER_DAY_CLOSED: "A later day is closed. Reopen the latest closed day first.",
  PERIOD_CLOSED: "That month is closed.",
  SLIP_USED: "This deposit slip is already recorded.",
  NO_BRANCH_ACCOUNT: "The branch has no active cash till or Gulf account.",
  LINE_DOES_NOT_FIT: "That statement line isn't open any more, or doesn't fit this transfer.",
  ALREADY_EXPLAINED: "Someone has already explained this.",
  MATCH_INSTEAD: "Match this money to its customer, or set it aside.",
  VERSION_CONFLICT: "This changed since you opened it. Reload to see the latest.",
  INVALID_STATE: "This changed since you opened it. Reload to see the latest.",
  FORBIDDEN: "Your roles don't allow this.",
};

export const DAY_STATUS: Record<string, { label: string; tone: string }> = {
  no_trade: { label: "No trade", tone: "bg-line text-ink-subtle" },
  not_counted: { label: "Not counted", tone: "bg-danger-50 text-danger" },
  counted: { label: "Counted, not closed", tone: "bg-warning-50 text-warning" },
  reopened: { label: "Reopened", tone: "bg-warning-50 text-warning" },
  closed: { label: "Closed", tone: "bg-success-50 text-success" },
};

export const ACCOUNT_STATE: Record<string, { label: string; tone: string }> = {
  agrees: { label: "Agrees", tone: "bg-success-50 text-success" },
  differs: { label: "Differs", tone: "bg-danger-50 text-danger" },
  no_statement: { label: "No statement yet", tone: "bg-line text-ink-subtle" },
};

export const ITEM_LABEL: Record<string, string> = {
  no_customer: "Money in with no customer",
  amount_differs: "Different amount on the statement",
  not_on_statement: "Recorded, not on the statement",
  code_used_twice: "Same code for two customers",
  transfer_late: "Moved, not yet on the other statement",
  released_unpaid: "Goods let go and still not paid",
  not_invoiced: "Delivered and paid, not invoiced",
  cash_with_driver: "Cash still with the driver",
  refund_late: "Refund sent, not on the statement",
};

export const TRANSFER_STATUS: Record<string, { label: string; tone: string }> = {
  in_transit: { label: "In transit", tone: "bg-warning-50 text-warning" },
  arrived: { label: "Arrived", tone: "bg-success-50 text-success" },
  cancelled: { label: "Cancelled", tone: "bg-line text-ink-subtle" },
};

export const BALANCE_STATE: Record<string, { label: string; tone: string }> = {
  missing: { label: "To enter", tone: "bg-warning-50 text-warning" },
  agrees: { label: "Agrees", tone: "bg-success-50 text-success" },
  explained: { label: "Explained", tone: "bg-success-50 text-success" },
  differs: { label: "Differs", tone: "bg-danger-50 text-danger" },
};

export interface DayBranch {
  id: string;
  name: string;
}

/** The branches whose day the user may count or close. */
export function dayBranches(me: Me): DayBranch[] {
  return me.branches
    .filter(
      (b) =>
        b.branch.active &&
        b.permissions.some((p) => p === "finance.counter" || p === "finance.till.close"),
    )
    .map((b) => ({ id: b.branch.id, name: b.branch.name }));
}

/** The branch shown first: the working branch when it counts cash, else the first. */
export function firstBranch(me: Me, branches: DayBranch[]): string | undefined {
  return (branches.find((b) => b.id === me.working_branch_id) ?? branches[0])?.id;
}

const key = ["daily-close"] as const;

function useDone() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: key });
    void qc.invalidateQueries({ queryKey: financeKey });
  };
}

const header = (idem: string) => ({ "Idempotency-Key": idem });

export function useDayView(branchId: string | undefined, day: string | undefined) {
  return useQuery<DayView, ApiError>({
    queryKey: [...key, "day", branchId, day ?? "today"],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/branch-days/day", {
          params: { query: { branch_id: branchId!, day } },
        }),
      ),
    enabled: !!branchId,
  });
}

export function useRecentDays(branchId: string | undefined) {
  return useQuery<BranchDay[], ApiError>({
    queryKey: [...key, "recent", branchId],
    queryFn: () =>
      call(api.GET("/api/v1/finance/branch-days", { params: { query: { branch_id: branchId } } })),
    enabled: !!branchId,
  });
}

export function useCountCash() {
  const done = useDone();
  return useMutation<BranchDay, ApiError, { body: Schemas["CountCashRequest"]; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(api.POST("/api/v1/finance/branch-days", { params: { header: header(idem) }, body })),
    onSuccess: done,
  });
}

export type Notes = Omit<Schemas["NoteBranchDayRequest"], "expected_version">;

export type DayStep =
  { step: "notes"; notes: Notes } | { step: "close" } | { step: "reopen"; reason: string };

export function useDayStep() {
  const done = useDone();
  return useMutation<BranchDay, ApiError, { day: BranchDay; move: DayStep; idem: string }>({
    mutationFn: ({ day, move, idem }) => {
      const params = { path: { id: day.id }, header: header(idem) };
      const expected_version = day.version;
      if (move.step === "notes")
        return call(
          api.POST("/api/v1/finance/branch-days/{id}/notes", {
            params,
            body: { expected_version, ...move.notes },
          }),
        );
      if (move.step === "close")
        return call(
          api.POST("/api/v1/finance/branch-days/{id}/close", {
            params,
            body: { expected_version },
          }),
        );
      return call(
        api.POST("/api/v1/finance/branch-days/{id}/reopen", {
          params,
          body: { expected_version, reason: move.reason },
        }),
      );
    },
    onSuccess: done,
  });
}

export function useReconciliation(day: string | undefined) {
  return useQuery<Reconciliation, ApiError>({
    queryKey: [...key, "page", day ?? "yesterday"],
    queryFn: () => call(api.GET("/api/v1/finance/reconciliation", { params: { query: { day } } })),
  });
}

export function useExplain() {
  const done = useDone();
  return useMutation<unknown, ApiError, { item: OpenItem; reason: string; idem: string }>({
    mutationFn: ({ item, reason, idem }) =>
      call(
        api.POST("/api/v1/finance/reconciliation/explanations", {
          params: { header: header(idem) },
          body: { kind: item.kind, object_id: item.object_id, reason },
        }),
      ),
    onSuccess: done,
  });
}

export function useTransfers(branchId: string | undefined, open: boolean, enabled = true) {
  return useQuery<MoneyTransfer[], ApiError>({
    queryKey: [...key, "transfers", branchId, open],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/money-transfers", {
          params: { query: { branch_id: branchId, open } },
        }),
      ),
    enabled,
  });
}

export function useBankCash() {
  const done = useDone();
  return useMutation<MoneyTransfer, ApiError, { body: Schemas["BankCashRequest"]; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(api.POST("/api/v1/finance/bankings", { params: { header: header(idem) }, body })),
    onSuccess: done,
  });
}

export function useMoveMoney() {
  const done = useDone();
  return useMutation<
    MoneyTransfer,
    ApiError,
    { body: Schemas["MoneyTransferRequest"]; idem: string }
  >({
    mutationFn: ({ body, idem }) =>
      call(api.POST("/api/v1/finance/money-transfers", { params: { header: header(idem) }, body })),
    onSuccess: done,
  });
}

export type TransferStep =
  | { step: "match"; line: TransferLine }
  | { step: "unmatch"; line: TransferLine; reason: string }
  | { step: "cancel"; reason: string };

export function useTransferStep() {
  const done = useDone();
  return useMutation<
    MoneyTransfer,
    ApiError,
    { transfer: MoneyTransfer; move: TransferStep; idem: string }
  >({
    mutationFn: ({ transfer, move, idem }) => {
      const params = { path: { id: transfer.id }, header: header(idem) };
      const expected_version = transfer.version;
      if (move.step === "match")
        return call(
          api.POST("/api/v1/finance/money-transfers/{id}/match", {
            params,
            body: {
              expected_version,
              line_id: move.line.line_id,
              line_version: move.line.line_version,
            },
          }),
        );
      if (move.step === "unmatch")
        return call(
          api.POST("/api/v1/finance/money-transfers/{id}/unmatch", {
            params,
            body: { expected_version, line_id: move.line.line_id, reason: move.reason },
          }),
        );
      return call(
        api.POST("/api/v1/finance/money-transfers/{id}/cancel", {
          params,
          body: { expected_version, reason: move.reason },
        }),
      );
    },
    onSuccess: done,
  });
}

export function useStatementBalances(month: string) {
  return useQuery<StatementBalance[], ApiError>({
    queryKey: [...key, "balances", month],
    queryFn: () =>
      call(api.GET("/api/v1/finance/statement-balances", { params: { query: { month } } })),
  });
}

export function useRecordBalance() {
  const done = useDone();
  return useMutation<
    StatementBalance,
    ApiError,
    { body: Schemas["StatementBalanceRequest"]; idem: string }
  >({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/finance/statement-balances", { params: { header: header(idem) }, body }),
      ),
    onSuccess: done,
  });
}
