//! My Tasks calls (plan `sales-customers` phase 4): one read, waiting or done. Kept fresh on
//! focus: approvals happen on other pages and by other people.

import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import type { TaskType, TaskView } from "./labels";

export const tasksKey = ["my-tasks"] as const;

export interface TaskFilter {
  view: TaskView;
  type?: TaskType;
  branch_id?: string;
  limit?: number;
}

export function useMyTasks(filter: TaskFilter, enabled = true) {
  return useQuery<Schemas["TaskPageDto"], ApiError>({
    queryKey: [...tasksKey, filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/my-tasks", {
          params: {
            query: {
              view: filter.view,
              limit: filter.limit ?? 200,
              ...(filter.type ? { type: filter.type } : {}),
              ...(filter.branch_id ? { branch_id: filter.branch_id } : {}),
            },
          },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
    refetchOnMount: "always",
  });
}

/** How many tasks wait for the caller: the badge on the My Tasks tile. */
export function useWaitingCount(enabled: boolean) {
  const q = useQuery<Schemas["TaskPageDto"], ApiError>({
    queryKey: [...tasksKey, "count"],
    queryFn: () =>
      call(api.GET("/api/v1/my-tasks", { params: { query: { view: "waiting", limit: 1 } } })),
    enabled,
    refetchOnMount: "always",
  });
  return q.data?.total ?? null;
}
