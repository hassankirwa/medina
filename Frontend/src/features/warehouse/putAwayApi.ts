//! Put-away and refill calls (warehouse plan Phase 5): stock waiting to be put away, bin
//! suggestions, pick bin minimum and maximum, and refill tasks.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me, type Schemas } from "../../api/client";

export type WaitingStock = Schemas["WaitingStockDto"];
export type UnitRef = Schemas["UnitRefDto"];
export type Goods = Schemas["PutAwayGoodsRequest"];
export type PutAwaySuggestion = Schemas["PutAwaySuggestionDto"];
export type PutAwayDone = Schemas["PutAwayDto"];
export type PickBinSetting = Schemas["PickBinSettingDto"];
export type SetPickBin = Schemas["SetPickBinRequest"];
export type WarehouseTask = Schemas["WarehouseTaskDto"];
export type RefillSource = Schemas["RefillSourceDto"];
export type TakeRefill = Schemas["TakeRefillRequest"];

const key = ["warehouse-put-away"] as const;

/** Plain words for the put-away and refill refusals; the server's own sentence shows under them. */
export const PUT_AWAY_ERROR: Record<string, string> = {
  NOT_RELEASED: "This stock is not released for use yet, or not that much is here.",
  CONTROLLED_UNKNOWN:
    "The pharmacist has not yet said whether this product is controlled. Ask them first.",
  MIXED_STORAGE: "These goods need different kinds of storage. Put them away one lot at a time.",
  WHOLE_UNIT_ONLY: "Only a whole pallet or case can go straight to a dispatch lane.",
  UNIT_NOT_HERE: "That pallet or case is not at this location any more.",
  NO_BIN: "No free bin fits these goods. Ask the head of the warehouse.",
  STORAGE_RULE: "This bin can't take these goods.",
  ZONE_STATUS: "That bin is closed or not for storage. Choose another bin.",
  INSUFFICIENT_STOCK: "There is not that much here any more. Reload and try again.",
  NOT_PICK_BIN: "That location is not a pick bin.",
  PICK_BIN_SETTING:
    "That product can't be kept in this bin, or the maximum is more than the bin holds.",
  TASK_NOT_OPEN: "This task is no longer open. Someone may have done it already.",
  TASK_NOT_IN_LIFT: "This refill is not waiting in the lift.",
  LOT_ORDER: "An earlier-expiring lot is waiting: take it first, or say why not.",
  VERSION_CONFLICT: "Someone changed this first. Reload to see their changes.",
  FORBIDDEN: "You don't have permission to do this at this branch.",
};

/** Zone types in words. */
const ZONE_WORDS: Record<string, string> = {
  receiving: "Receiving",
  quarantine: "Quarantine",
  hold: "On hold",
  staging: "Staging",
  cold: "Cold room",
  controlled: "Controlled drugs",
  bulk: "Pallet racks",
  pick: "Pick shelves",
  dispatch: "Dispatch lane",
};

export const zoneWords = (z: string) => ZONE_WORDS[z] ?? z;

export interface PutAwayAccess {
  /** Sites where the user moves stock (`warehouse.stock.move`), the working branch first. */
  sites: Array<{ id: string; name: string }>;
  /** Sites where the user sets pick bin minimum and maximum (`warehouse.bins.manage`). */
  binSites: Array<{ id: string; name: string }>;
}

function sitesWith(me: Me, perm: string) {
  return me.branches
    .filter((b) => b.branch.active && b.permissions.includes(perm))
    .map((b) => b.branch)
    .sort((a, b) => Number(b.id === me.working_branch_id) - Number(a.id === me.working_branch_id))
    .map((b) => ({ id: b.id, name: b.name }));
}

export function putAwayAccess(me: Me): PutAwayAccess {
  return {
    sites: sitesWith(me, "warehouse.stock.move"),
    binSites: sitesWith(me, "warehouse.bins.manage"),
  };
}

export function useWaitingStock(branchId: string) {
  return useQuery<WaitingStock[], ApiError>({
    queryKey: [...key, "waiting", branchId],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/put-away", {
          params: { path: { branch_id: branchId } },
        }),
      ),
    enabled: !!branchId,
  });
}

export function useSuggestBins(branchId: string) {
  return useMutation<PutAwaySuggestion, ApiError, Schemas["SuggestRequest"]>({
    mutationFn: (body) =>
      call(
        api.POST("/api/v1/branches/{branch_id}/put-away/suggestions", {
          params: { path: { branch_id: branchId } },
          body,
        }),
      ),
  });
}

export function usePutAway(branchId: string) {
  const qc = useQueryClient();
  return useMutation<PutAwayDone, ApiError, { body: Schemas["PutAwayRequest"]; idem: string }>({
    mutationFn: ({ body, idem }) =>
      call(
        api.POST("/api/v1/branches/{branch_id}/put-away", {
          params: { path: { branch_id: branchId }, header: { "Idempotency-Key": idem } },
          body,
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function usePickBinSettings(branchId: string) {
  return useQuery<PickBinSetting[], ApiError>({
    queryKey: [...key, "pick-bins", branchId],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/pick-bin-settings", {
          params: { path: { branch_id: branchId } },
        }),
      ),
    enabled: !!branchId,
  });
}

export function useSetPickBin(branchId: string) {
  const qc = useQueryClient();
  return useMutation<
    PickBinSetting,
    ApiError,
    { locationId: string; body: SetPickBin; idem: string }
  >({
    mutationFn: ({ locationId, body, idem }) =>
      call(
        api.PUT("/api/v1/branches/{branch_id}/pick-bin-settings/{location_id}", {
          params: {
            path: { branch_id: branchId, location_id: locationId },
            header: { "Idempotency-Key": idem },
          },
          body,
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

export function useWarehouseTasks(branchId: string, all: boolean) {
  return useQuery<WarehouseTask[], ApiError>({
    queryKey: [...key, "tasks", branchId, all],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/warehouse-tasks", {
          params: { path: { branch_id: branchId }, query: { status: all ? "all" : "open" } },
        }),
      ),
    enabled: !!branchId,
  });
}

export function useWarehouseTask(taskId: string) {
  return useQuery<WarehouseTask, ApiError>({
    queryKey: [...key, "task", taskId],
    queryFn: () =>
      call(api.GET("/api/v1/warehouse-tasks/{task_id}", { params: { path: { task_id: taskId } } })),
  });
}

export type TaskAction =
  | { action: "take"; body: TakeRefill }
  | { action: "place"; body: Schemas["TaskVersionRequest"] }
  | { action: "cancel"; body: Schemas["CancelTaskRequest"] };

export function useTaskAction(taskId: string) {
  const qc = useQueryClient();
  return useMutation<WarehouseTask, ApiError, TaskAction & { idem: string }>({
    mutationFn: (a) => {
      const params = { path: { task_id: taskId }, header: { "Idempotency-Key": a.idem } };
      switch (a.action) {
        case "take":
          return call(api.POST("/api/v1/warehouse-tasks/{task_id}/take", { params, body: a.body }));
        case "place":
          return call(
            api.POST("/api/v1/warehouse-tasks/{task_id}/place", { params, body: a.body }),
          );
        case "cancel":
          return call(
            api.POST("/api/v1/warehouse-tasks/{task_id}/cancel", { params, body: a.body }),
          );
      }
    },
    onSuccess: (t) => {
      qc.setQueryData([...key, "task", taskId], t);
      void qc.invalidateQueries({ queryKey: [...key, "tasks"] });
      void qc.invalidateQueries({ queryKey: [...key, "pick-bins"] });
    },
  });
}

export const TASK_STATUS: Record<string, string> = {
  open: "Open",
  in_lift: "In the lift",
  done: "Done",
  cancelled: "Cancelled",
};

export const TASK_TONE: Record<string, string> = {
  open: "bg-warning-50 text-warning",
  in_lift: "bg-info-50 text-brand-700",
  done: "bg-success-50 text-success",
  cancelled: "bg-surface text-ink-muted",
};
